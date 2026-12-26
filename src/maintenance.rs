//! Explicit maintenance commands. Validate the entire plan before moving any user files.
use crate::{api, doc::*, media::stop_flag};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};
fn linked(p: &Path) -> Result<bool> {
    let meta = p.symlink_metadata()?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        Ok(meta.file_attributes() & 0x400 != 0)
    }
    #[cfg(not(windows))]
    {
        Ok(meta.is_symlink())
    }
}
fn walk(dir: &Path, paths: &mut Vec<PathBuf>) -> Result<()> {
    ensure!(!linked(dir)?, "工程目录包含链接，请手动检查");
    for f in fs::read_dir(dir)? {
        let p = f?.path();
        ensure!(!linked(&p)?, "工程中包含链接，已停止操作");
        if p.is_dir() {
            walk(&p, paths)?;
        } else {
            paths.push(p);
        }
    }
    Ok(())
}
fn migrate(source: &Path, dry: bool) -> Result<Value> {
    let source = std::path::absolute(source)?;
    ensure!(!linked(&source)?, "不能迁移链接");
    let mut paths = vec![];
    if source.is_dir() {
        walk(&source, &mut paths)?;
    } else {
        ensure!(legacy(&source), "请选择 .yingzi.json 文件或文件夹");
        paths.push(source);
    }
    let mut plan = vec![];
    for p in paths.into_iter().filter(|p| legacy(p)) {
        let d = Doc::decode(&p, read_json(&p)?)?;
        let dst = p.with_extension("").with_extension("yingziproj");
        ensure!(!dst.try_exists()?, "同名工程已存在，不能覆盖");
        let digest = format!("{:x}", Sha256::digest(fs::read(&p)?));
        plan.push(json!({"source":p,"target":dst,"cue_count":d.cues.len(),"sha256":digest}));
    }
    if !dry {
        let mut moved = vec![];
        for entry in &plan {
            let src = Path::new(text(entry, "source"));
            let dst = Path::new(text(entry, "target"));
            let apply = || -> Result<()> {
                ensure!(
                    !linked(src)?
                        && !dst.try_exists()?
                        && format!("{:x}", Sha256::digest(fs::read(src)?)) == entry["sha256"],
                    "工程在迁移期间发生变化"
                );
                fs::rename(src, dst)?;
                Ok(())
            };
            if let Err(e) = apply() {
                for (a, b) in moved.iter().rev() {
                    fs::rename(b, a)?;
                }
                return Err(e);
            }
            moved.push((src, dst));
        }
    }
    Ok(json!({"dry_run":dry,"projects":plan}))
}
pub fn legacy(p: &Path) -> bool {
    p.file_name().is_some_and(|s| {
        s.to_string_lossy()
            .to_ascii_lowercase()
            .ends_with(".yingzi.json")
    })
}

struct Rewrite {
    name: PathBuf,
    before: Vec<u8>,
    after: Vec<u8>,
    time: std::time::SystemTime,
}
struct Relocation {
    from: PathBuf,
    to: PathBuf,
    edits: Vec<Rewrite>,
    projects: Vec<PathBuf>,
}
impl Relocation {
    fn plan(from: &Path, to: &Path) -> Result<Self> {
        ensure!(!to.try_exists()?, "已有同名工程目录，不能覆盖");
        let mut paths = vec![];
        walk(from, &mut paths)?;
        let mut edits = vec![];
        let mut projects = vec![];
        for path in paths {
            let is_project = ext(&path) == "yingziproj";
            if !is_project && !path.ends_with(".pipeline/state.json") {
                continue;
            }
            let mut data = read_json(&path)?;
            ensure!(data.is_object(), "工程或缓存无效");
            let relative = path.strip_prefix(from)?;
            if is_project {
                Doc::decode(&path, data.clone())?;
                if !relative.starts_with(".history") {
                    projects.push(to.join(relative));
                }
            }
            let mut changed = false;
            for pointer in [
                "/video",
                "/workspace",
                "/options/video",
                "/options/output",
                "/options/project_path",
                "/options/resume_project",
                "/editor/last_export_target",
                "/fingerprint/video",
            ] {
                if let Some(value) = data.pointer_mut(pointer) {
                    if let Some(s) = value.as_str() {
                        if let Ok(rel) = Path::new(s).strip_prefix(from) {
                            *value = json!(to.join(rel));
                            changed = true;
                        }
                    }
                }
            }
            if changed {
                edits.push(Rewrite {
                    name: relative.to_owned(),
                    before: fs::read(&path)?,
                    after: serde_json::to_vec(&data)?,
                    time: path.metadata()?.modified()?,
                });
            }
        }
        Ok(Self {
            from: from.into(),
            to: to.into(),
            edits,
            projects,
        })
    }
    fn apply(&self, reverse: bool) -> Result<()> {
        let (src, dst) = if reverse {
            (&self.to, &self.from)
        } else {
            (&self.from, &self.to)
        };
        ensure!(
            !dst.try_exists()? && !linked(src)?,
            "移动目标已存在或来源发生变化"
        );
        fs::rename(src, dst)?;
        let write = |edit: &Rewrite, undo: bool| -> Result<()> {
            let path = dst.join(&edit.name);
            atomic(&path, if undo { &edit.before } else { &edit.after })?;
            fs::File::options()
                .write(true)
                .open(path)?
                .set_modified(edit.time)?;
            Ok(())
        };
        for (i, edit) in self.edits.iter().enumerate() {
            if let Err(e) = write(edit, reverse) {
                for before in self.edits[..=i].iter().rev() {
                    write(before, !reverse)?;
                }
                fs::rename(dst, src)?;
                return Err(e);
            }
        }
        Ok(())
    }
}
pub fn relocate(src: &Path, dst: &Path) -> Result<()> {
    Relocation::plan(src, dst)?.apply(false)
}
fn organize(source: &Path, destination: &Path, dry: bool) -> Result<Value> {
    let from = std::path::absolute(source)?;
    let to = std::path::absolute(destination)?;
    ensure!(
        !from.starts_with(&to) && !to.starts_with(&from),
        "不能嵌套工程目录"
    );
    let mut plan = vec![];
    let mut projects = vec![];
    for entry in fs::read_dir(&from)? {
        let p = entry?.path();
        if !p.is_dir() || linked(&p)? || !files(&p).iter().any(|q| ext(q) == "yingziproj") {
            continue;
        }
        let item = Relocation::plan(&p, &to.join(p.file_name().unwrap()))?;
        projects.extend(item.projects.clone());
        plan.push(item);
    }
    if !dry {
        fs::create_dir_all(&to)?;
        for (i, item) in plan.iter().enumerate() {
            if let Err(e) = item.apply(false) {
                for old in plan[..i].iter().rev() {
                    old.apply(true)?;
                }
                return Err(e);
            }
        }
    }
    Ok(json!({"dry_run":dry,"projects":projects}))
}
fn compare(root: &Path, path: &Path, start: usize, count: usize, limit: u64) -> Result<Value> {
    ensure!(
        (1..=10).contains(&count) && start > 0 && (1..=30).contains(&limit),
        "对比参数越界"
    );
    let d = Doc::load(path)?;
    let ids = (start - 1..d.cues.len()).take(count).collect::<Vec<_>>();
    ensure!(!ids.is_empty(), "指定范围没有字幕");
    let mut settings = api::settings(root)?;
    settings[api::LLM]["timeout"] = json!(number(&settings[api::LLM], "timeout", 60.).min(60.));
    let usage = Arc::new(Mutex::new(api::Usage {
        limit: Some(limit),
        ..Default::default()
    }));
    let api = api::Api::new(&settings, api::LLM, usage.clone())?;
    let mut report = json!({"model":settings[api::LLM]["model"],"sample":ids.iter().map(|&i|json!({"id":i+1,"original":d.cues[i].text,"existing_translation":d.cues[i].translation})).collect::<Vec<_>>()});
    let stop = stop_flag();
    for (name, n) in [("single", 1), ("grouped", count)] {
        let now = Instant::now();
        let before = usage.lock().unwrap().calls;
        let mut result = json!({"translations":{},"failures":{}});
        for group in ids.chunks(n) {
            match api.chat(&d.cues, group, &d.options, false, &stop) {
                Ok(map) => {
                    for (i, val) in map {
                        result["translations"][(i + 1).to_string()] = json!(val);
                    }
                }
                Err(e) => {
                    for i in group {
                        result["failures"][(i + 1).to_string()] = json!(e.to_string());
                    }
                }
            }
        }
        let mut u = usage.lock().unwrap();
        result["requests"] = json!(u.calls - before);
        result["diagnostics"] = json!(std::mem::take(&mut u.diagnostics));
        result["seconds"] = json!(now.elapsed().as_secs_f64());
        report["modes"][name] = result;
    }
    Ok(report)
}
pub fn is_command(args: &[OsString]) -> bool {
    matches!(
        args.first().and_then(|x| x.to_str()),
        Some(
            "--migrate-projects"
                | "--organize-projects"
                | "--evaluate-translation"
                | "--install-models"
        )
    )
}
pub fn run(root: &Path, args: &[OsString]) -> Result<()> {
    let arg = |k: &str| -> Option<&OsString> {
        args.iter()
            .position(|s| s == k)
            .and_then(|i| args.get(i + 1))
    };
    let path = || args.get(1).map(Path::new).context("未指定工程路径");
    let dry = args.iter().any(|s| s == "--dry-run");
    let option = |k: &str, default: usize| -> Result<usize> {
        Ok(arg(k)
            .map(|s| s.to_string_lossy().parse())
            .transpose()?
            .unwrap_or(default))
    };
    let action = args[0].to_string_lossy();
    if action == "--install-models" {
        return crate::assets::setup(
            root,
            arg("--profile")
                .and_then(|s| s.to_str())
                .context("请指定安装方案")?,
            arg("--device")
                .and_then(|s| s.to_str())
                .context("请指定安装设备")?,
        );
    }
    let log = root.join("logs");
    let eval = action == "--evaluate-translation";
    let output = arg(if eval { "--output" } else { "--report" })
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            log.join(if eval {
                "translation-comparison.json"
            } else {
                "project-maintenance.json"
            })
        });
    ensure!(
        ext(&output) == "json"
            && !legacy(&output)
            && !output.ends_with("settings.json")
            && !output.ends_with("state.json"),
        "请指定独立的 JSON 报告文件"
    );
    let result = match action.as_ref() {
        "--migrate-projects" => migrate(path()?, dry)?,
        "--organize-projects" => organize(
            &arg("--source")
                .map(PathBuf::from)
                .unwrap_or_else(|| root.join("output")),
            &arg("--destination")
                .map(PathBuf::from)
                .unwrap_or_else(|| root.join("projects")),
            dry,
        )?,
        _ => compare(
            root,
            path()?,
            option("--start", 1)?,
            option("--count", 3)?,
            option("--request-limit", 8)? as u64,
        )?,
    };
    write_json(&output, &result)
}

#[test]
fn migration_and_organizing_preserve_data() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let old = root.join("output/demo");
    fs::create_dir_all(old.join("work/.pipeline"))?;
    let src = old.join("test.yingzi.json");
    let file = old.join("test.yingziproj");
    let video = old.join("media.mp4");
    fs::write(&video, "ok")?;
    write_json(
        &src,
        &json!({"version":1,"video":video,"status":"draft","cues":[],"workspace":old.join("work")}),
    )?;
    let data = fs::read(&src)?;
    migrate(&src, true)?;
    assert!(src.is_file());
    migrate(&src, false)?;
    assert_eq!(fs::read(&file)?, data);
    Doc::load(&file)?.snapshot("迁移前")?;
    write_json(
        &old.join("work/.pipeline/state.json"),
        &json!({"fingerprint":{"video":video}}),
    )?;
    organize(&root.join("output"), &root.join("projects"), false)?;
    let path = root.join("projects/demo/test.yingziproj");
    let d = Doc::load(&path)?;
    assert!(d.video.is_file());
    assert_eq!(
        read_json(&d.cache().join("state.json"))?["fingerprint"]["video"],
        json!(d.video)
    );
    assert_eq!(d.history_entry(&d.versions()[0])?.video, d.video);
    trash(root, &path, false)?;
    trash(
        root,
        &root.join("projects/.trash/demo/test.yingziproj"),
        true,
    )?;
    assert_eq!(Doc::load(&path)?.video, d.video);
    Ok(())
}
