use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::Write,
    path::{Path, PathBuf},
};
use yingzi::{
    doc::{self, flag, ms, sec, text, Cue, Doc},
    formats, mcp_write_lock, media,
};

pub fn local_path(path: &Path) -> Result<()> {
    ensure!(path.is_absolute(), "请提供本地文件的绝对路径");
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        ensure!(
            matches!(path.components().next(), Some(Component::Prefix(p))
                if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
                && !path
                    .components()
                    .any(|part| matches!(part, Component::Normal(s)
                    if s.to_string_lossy().contains(':'))),
            "仅支持本地盘符路径"
        );
    }
    Ok(())
}

fn input(args: &Value, key: &str) -> Result<PathBuf> {
    let path = PathBuf::from(text(args, key));
    local_path(&path)?;
    ensure!(path.is_file(), "{key} 指向的文件不存在");
    local_path(&path.canonicalize()?)?;
    Ok(path)
}

pub fn media_path(args: &Value) -> Result<PathBuf> {
    let path = input(args, "media_path")?;
    ensure!(media::supported(&path), "不支持的音视频格式");
    Ok(path)
}

/// Mutations can only target an active project, not a snapshot or an external copy.
pub fn project(root: &Path, args: &Value) -> Result<Doc> {
    let path = input(args, "project_path")?.canonicalize()?;
    let base = root.join("projects").canonicalize()?;
    ensure!(
        path.parent().and_then(Path::parent) == Some(base.as_path()),
        "只能操作当前映字工程库中的工程"
    );
    let member = doc::library(root, false)
        .into_iter()
        .find(|p| p.canonicalize().ok().as_ref() == Some(&path))
        .context("工程不在当前工程库中")?;
    Doc::load(&member)
}

fn revision(p: &Doc) -> Result<String> {
    Ok(format!("{:x}", Sha256::digest(p.encoded()?)))
}

fn page<'a, T>(args: &Value, items: &'a [T]) -> (&'a [T], Option<usize>) {
    let start = (args["offset"].as_u64().unwrap() as usize).min(items.len());
    let end = (start + args["limit"].as_u64().unwrap() as usize).min(items.len());
    (&items[start..end], (end < items.len()).then_some(end))
}

pub fn list(root: &Path, args: &Value) -> Result<Value> {
    let query = text(args, "query").to_lowercase();
    let paths: Vec<_> = doc::library(root, false)
        .into_iter()
        .filter(|p| doc::name(p).to_lowercase().contains(&query))
        .collect();
    let (slice, next) = page(args, &paths);
    let projects: Vec<_> = slice
        .iter()
        .map(|path| match Doc::load(path) {
            Ok(p) => json!({
                "project_path":path,"media_path":p.video,"status":p.status,"cue_count":p.cues.len(),
                "has_checkpoint":p.cache().join("state.json").is_file(),
                "recognition_backend":p.options["recognition_backend"],
                "track":yingzi::pipeline::track(&p)
            }),
            Err(e) => json!({"project_path":path,"error":e.to_string()}),
        })
        .collect();
    Ok(json!({"total":paths.len(),"projects":projects,"next_offset":next}))
}

struct Source {
    cues: Vec<Cue>,
    options: Value,
    revision: Option<String>,
    repairs: usize,
}

fn source(args: &Value) -> Result<Source> {
    let path = input(args, "path")?;
    match doc::ext(&path).as_str() {
        "yingziproj" => {
            let p = Doc::load(&path)?;
            Ok(Source {
                revision: Some(revision(&p)?),
                cues: p.cues,
                options: p.options,
                repairs: 0,
            })
        }
        "srt" => {
            let (cues, notes) = formats::read_srt(&path)?;
            Ok(Source {
                cues,
                options: json!({}),
                revision: None,
                repairs: notes.len(),
            })
        }
        _ => bail!("请选择 .yingziproj 或 .srt 文件"),
    }
}

pub fn read(args: &Value) -> Result<Value> {
    let src = source(args)?;
    let query = text(args, "query").to_lowercase();
    let issues_only = flag(args, "issues_only", false);
    let issues = |i: usize| src.cues[i].issues(i.checked_sub(1).map(|j| &src.cues[j]));
    let matches: Vec<_> = src
        .cues
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let hit = query.is_empty()
                || [&c.text, &c.translation, &c.speaker]
                    .iter()
                    .any(|s| s.to_lowercase().contains(&query));
            (hit && (!issues_only || !issues(i).is_empty())).then_some(i)
        })
        .collect();
    let (slice, next) = page(args, &matches);
    let rows: Vec<_> = slice
        .iter()
        .map(|&i| {
            let c = &src.cues[i];
            json!({
                "index":i+1,"start_ms":ms(c.start),"end_ms":ms(c.end),
                "text":c.text,"translation":c.translation,"speaker":c.speaker,
                "language":c.language,"reviewed":c.reviewed,"estimated":c.estimated,
                "issues":issues(i)
            })
        })
        .collect();
    Ok(json!({
        "revision":src.revision,"cue_count":src.cues.len(),"matched":matches.len(),
        "srt_repairs":src.repairs,"next_offset":next,"cues":rows
    }))
}

pub fn import(root: &Path, args: &Value, device: &str) -> Result<Value> {
    let video = media_path(args)?;
    let path = input(args, "srt_path")?;
    ensure!(doc::ext(&path) == "srt", "请选择 SRT 文件");
    let (cues, notes) = formats::read_srt(&path)?;
    let _lock = mcp_write_lock(root)?;
    let mut p = Doc::create(
        root,
        &video,
        json!({
            "language":cues[0].language,"track":0,"device":device,"bilingual":false,
            "recognition_backend":"local","translation_backend":"local","export_mode":"original"
        }),
    )?;
    p.cues = cues;
    p.status = "edited".into();
    p.save()?;
    Ok(json!({
        "project_path":p.path,"revision":revision(&p)?,"cue_count":p.cues.len(),
        "srt_repairs":notes.len(),"notes":notes.iter().take(20).collect::<Vec<_>>()
    }))
}

fn edit(c: &mut Cue, patch: &Value) -> bool {
    let old = c.clone();
    if let Some(s) = patch["text"].as_str() {
        c.set_source(s.trim().into());
    }
    if let Some(s) = patch["translation"].as_str() {
        c.translation = s.trim().into();
        c.translation_error.clear();
    }
    if let Some(s) = patch["speaker"].as_str() {
        c.speaker = s.trim().into();
    }
    if let Some(t) = patch["start_ms"].as_i64() {
        c.start = sec(t);
    }
    if let Some(t) = patch["end_ms"].as_i64() {
        c.end = sec(t);
    }
    if (c.start, c.end) != (old.start, old.end) {
        c.estimated = false;
    }
    if *c != old {
        c.reviewed = false;
    }
    if let Some(reviewed) = patch["reviewed"].as_bool() {
        c.reviewed = reviewed;
    }
    *c != old
}

pub fn update(root: &Path, args: &Value) -> Result<Value> {
    let _lock = mcp_write_lock(root)?;
    let mut p = project(root, args)?;
    ensure!(
        revision(&p)? == text(args, "revision"),
        "工程已改变，请重新读取字幕并核对序号"
    );
    ensure!(
        !matches!(p.status.as_str(), "recognizing" | "aligning"),
        "识别尚未完成"
    );
    let mut seen = HashSet::new();
    let mut changed = 0;
    for patch in args["changes"].as_array().unwrap() {
        let index = patch["index"].as_u64().unwrap() as usize;
        ensure!(seen.insert(index), "第 {index} 条重复提交");
        ensure!(
            patch.as_object().unwrap().len() > 1,
            "第 {index} 条没有修改字段"
        );
        let cue = p
            .cues
            .get_mut(index - 1)
            .with_context(|| format!("第 {index} 条不存在"))?;
        changed += usize::from(edit(cue, patch));
    }
    if changed > 0 {
        doc::validate(&p.cues)?;
        p.snapshot("MCP 校对前")?;
        p.status = "edited".into();
        p.save()?;
    }
    Ok(json!({"project_path":p.path,"revision":revision(&p)?,"changed":changed}))
}

pub fn export(args: &Value) -> Result<Value> {
    let out = Path::new(text(args, "output_path"));
    local_path(out)?;
    let dir = out.parent().context("请指定输出文件名")?;
    local_path(&dir.canonicalize().context("输出目录不存在")?)?;
    ensure!(!out.try_exists()?, "目标已存在，请更换文件名");
    let src = source(args)?;
    let mode = text(args, "mode");
    let format = doc::ext(out);
    let body = if format == "txt" {
        ensure!(!src.cues.is_empty(), "没有可导出的字幕");
        ensure!(
            mode == "original" || !src.cues.iter().any(Cue::pending),
            "仍有待翻译条目"
        );
        let mut body = String::new();
        for c in &src.cues {
            if !c.speaker.is_empty() {
                body.push_str(&c.speaker);
                body.push_str("  ");
            }
            body.push_str(&c.body(mode));
            body.push('\n');
        }
        body
    } else {
        formats::render(&src.cues, mode, &format, &src.options)?
    };
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(body.as_bytes())?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(out)?;
    Ok(json!({"output_path":out,"cue_count":src.cues.len(),"srt_repairs":src.repairs}))
}
