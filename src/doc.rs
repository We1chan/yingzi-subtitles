use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

pub fn read_json(p: &Path) -> Result<Value> {
    let b = fs::read_to_string(p)?;
    Ok(serde_json::from_str(b.trim_start_matches('\u{feff}'))?)
}
pub fn atomic(p: &Path, data: &[u8]) -> Result<()> {
    let dir = p.parent().context("没有目标文件夹")?;
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".yingzi-")
        .tempfile_in(dir)?;
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    for delay in [20, 50, 100, 200, 400, 800, 0] {
        match tmp.persist(p) {
            Ok(_) => return Ok(()),
            Err(e) if delay > 0 && matches!(e.error.raw_os_error(), Some(5 | 32 | 33)) => {
                tmp = e.file;
                std::thread::sleep(Duration::from_millis(delay));
            }
            Err(e) => return Err(e.error.into()),
        }
    }
    unreachable!()
}
pub fn write_json(p: &Path, v: &impl Serialize) -> Result<()> {
    atomic(p, &serde_json::to_vec(v)?)
}
pub fn files(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|d| d.path())
        .collect()
}
pub fn ext(p: &Path) -> String {
    p.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase()
}
pub fn name(p: &Path) -> String {
    p.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string()
}
pub fn safe(s: &str) -> String {
    let mut v: String = s
        .chars()
        .map(|c| {
            if "<>:\"/\\|?*".contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .take(72)
        .collect();
    v = v
        .trim_matches(|c: char| c.is_whitespace() || c == '.')
        .to_owned();
    let first = v.split('.').next().unwrap_or("").to_uppercase();
    if v.is_empty()
        || ["CON", "NUL", "AUX", "PRN"].contains(&first.as_str())
        || first.starts_with("COM")
        || first.starts_with("LPT")
    {
        v = format!("媒体_{v}")
    }
    v
}
pub fn id() -> String {
    Uuid::new_v4().simple().to_string()[..12].to_string()
}
pub fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
pub fn number(v: &Value, k: &str, default: f64) -> f64 {
    v[k].as_f64().unwrap_or(default)
}
pub fn flag(v: &Value, k: &str, default: bool) -> bool {
    v[k].as_bool().unwrap_or(default)
}
pub fn ms(t: f64) -> i64 {
    (t * 1000.).round() as i64
}
pub fn sec(n: i64) -> f64 {
    n as f64 / 1000.
}
pub fn stamp(t: f64) -> String {
    let n = ms(t).max(0);
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        n / 3600000,
        n / 60000 % 60,
        n / 1000 % 60,
        n % 1000
    )
}
pub fn parse_time(s: &str) -> Result<f64> {
    let vals = s
        .trim()
        .replace(',', ".")
        .split(':')
        .map(str::parse::<f64>)
        .collect::<Result<Vec<_>, _>>()?;
    ensure!(
        !vals.is_empty()
            && vals.len() <= 3
            && vals
                .iter()
                .enumerate()
                .all(|(i, t)| t.is_finite() && *t >= 0. && (i == 0 || *t < 60.)),
        "时间格式应为 00:00:01.250"
    );
    let t = vals.iter().fold(0., |a, x| a * 60. + x);
    ensure!(t < 3600000., "时间超出范围");
    Ok(sec(ms(t)))
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
    pub translation: String,
    pub language: String,
    pub translation_error: String,
    pub reviewed: bool,
    // Kept under editor in v1 files so legacy Cue(**item) can still read them.
    #[serde(skip)]
    pub speaker: String,
    #[serde(skip)]
    pub estimated: bool,
}
impl Cue {
    pub fn new(start: f64, end: f64, text: &str, language: &str) -> Self {
        Self {
            start: sec(ms(start)),
            end: sec(ms(end)),
            text: text.to_string(),
            language: language.to_string(),
            ..Default::default()
        }
    }
    pub fn pending(&self) -> bool {
        matches!(self.language.as_str(), "English" | "Japanese")
            && (self.translation.trim().is_empty() || !self.translation_error.is_empty())
    }
    pub fn set_source(&mut self, s: String) {
        if self.text != s {
            self.text = s;
            self.translation.clear();
            self.translation_error.clear();
            self.reviewed = false;
        }
    }
    pub fn body(&self, mode: &str) -> String {
        let a = self.text.trim();
        let b = self.translation.trim();
        if mode == "original" || b.is_empty() || a == b {
            a.into()
        } else if mode == "translated" {
            b.into()
        } else {
            format!("{a}\n{b}")
        }
    }
    pub fn issues(&self, prev: Option<&Cue>) -> Vec<&'static str> {
        let mut issues = vec![];
        if !self.translation_error.is_empty() {
            issues.push("待重试");
        } else if self.pending() {
            issues.push("待翻译");
        }
        if self.estimated && !self.reviewed {
            issues.push("时间待核对");
        }
        let t = self.end - self.start;
        let en = self.translation.is_empty() && self.language == "English";
        let len = if self.translation.is_empty() {
            &self.text
        } else {
            &self.translation
        }
        .chars()
        .count();
        if t < 0.7 {
            issues.push("过短");
        }
        if t > 7. {
            issues.push("过长");
        }
        if len as f64 > t * if en { 25. } else { 15. } {
            issues.push("过快");
        }
        if len > if en { 112 } else { 44 } {
            issues.push("行过长");
        }
        if !self.translation.is_empty()
            && prev.is_some_and(|p| p.translation == self.translation && p.text != self.text)
        {
            issues.push("重复译文");
        }
        issues
    }
}
pub fn validate(c: &[Cue]) -> Result<()> {
    let mut last = 0;
    for (i, x) in c.iter().enumerate() {
        ensure!(
            x.start.is_finite()
                && x.end.is_finite()
                && x.start >= 0.
                && ms(x.start) >= last
                && ms(x.end) > ms(x.start)
                && x.end < 3600000.
                && !x.text.trim().is_empty(),
            "第 {} 条字幕为空、时间无效或与上一条重叠",
            i + 1
        );
        last = ms(x.end);
    }
    Ok(())
}
fn object() -> Value {
    json!({})
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Doc {
    pub version: u8,
    pub video: PathBuf,
    pub cues: Vec<Cue>,
    #[serde(default = "object")]
    pub options: Value,
    #[serde(default = "object")]
    pub editor: Value,
    #[serde(default)]
    pub status: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
    #[serde(skip)]
    pub path: PathBuf,
}
impl Doc {
    pub fn create(root: &Path, video: &Path, opts: Value) -> Result<Self> {
        let title = safe(&name(video));
        let dir = root.join("projects").join(format!(
            "{}_{}",
            title.chars().take(48).collect::<String>(),
            id()
        ));
        fs::create_dir_all(&dir)?;
        let p = Self {
            version: 1,
            video: video.into(),
            options: opts,
            editor: object(),
            cues: vec![],
            status: "draft".into(),
            extra: BTreeMap::new(),
            path: dir.join(format!("{title}.yingziproj")),
        };
        p.save()?;
        Ok(p)
    }
    pub fn load(path: &Path) -> Result<Self> {
        ensure!(ext(path) == "yingziproj", "请选择映字工程");
        Self::decode(path, read_json(path)?)
    }
    pub(crate) fn decode(path: &Path, data: Value) -> Result<Self> {
        let mut p: Self = serde_json::from_value(data)?;
        ensure!(
            p.version == 1 && p.options.is_object() && p.editor.is_object(),
            "工程版本或设置无效"
        );
        p.path = path.into();
        validate(&p.cues)?;
        if let Some(s) = p.extra.get("video_relative").and_then(Value::as_str) {
            let f = p.folder().join(s);
            if f.is_file() && !p.video.is_file() {
                p.video = f;
            }
        }
        if p.video.is_relative() && !p.video.as_os_str().is_empty() {
            p.video = p.folder().join(&p.video);
        }
        if let Some(v) = p.editor["rust_speakers"].as_object() {
            for c in &mut p.cues {
                if let Some(n) = v.get(&ms(c.start).to_string()).and_then(Value::as_str) {
                    c.speaker = n.to_owned()
                }
            }
        }
        if let Some(v) = p.editor["rust_estimated"].as_array() {
            for c in &mut p.cues {
                c.estimated = v.contains(&json!(ms(c.start)));
            }
        }
        Ok(p)
    }
    pub fn history_entry(&self, path: &Path) -> Result<Self> {
        ensure!(
            self.versions().iter().any(|p| p == path) && !path.is_symlink(),
            "请选择当前工程的历史版本"
        );
        // Resolve media relative to the project, not the snapshot subdirectory.
        Self::decode(&self.path, read_json(path)?)
    }
    pub fn adopt(root: &Path, source: &Path) -> Result<Self> {
        use sha2::{Digest, Sha256};
        let mut p = if crate::maintenance::legacy(source) {
            Self::decode(source, read_json(source)?)?
        } else {
            Self::load(source)?
        };
        let canonical = source.canonicalize()?;
        let paths = library(root, false);
        if let Some(path) = paths
            .iter()
            .find(|f| f.canonicalize().ok().as_ref() == Some(&canonical))
        {
            p.path = path.clone();
            return Ok(p);
        }
        let digest = format!("{:x}", Sha256::digest(fs::read(source)?));
        for path in paths {
            if let Ok(meta) = read_json(&path.with_file_name(".project-meta.json")) {
                if text(&meta, "imported_hash") == digest
                    && Path::new(text(&meta, "imported_from"))
                        .canonicalize()
                        .ok()
                        .as_ref()
                        == Some(&canonical)
                {
                    if let Ok(existing) = Self::load(&path) {
                        return Ok(existing);
                    }
                }
            }
        }
        let title = if crate::maintenance::legacy(source) {
            name(&source.with_extension(""))
        } else {
            name(source)
        };
        let d = p.clone_to(root, &title)?;
        write_json(
            &d.folder().join(".project-meta.json"),
            &json!({"imported_from":std::path::absolute(source)?,"imported_hash":digest}),
        )?;
        Ok(d)
    }
    pub fn folder(&self) -> &Path {
        self.path.parent().unwrap()
    }
    pub fn work(&self) -> PathBuf {
        // Never use an external workspace from an imported document as a write destination.
        if let Some(w) = self.extra.get("workspace_relative").and_then(Value::as_str) {
            let p = Path::new(w);
            if p == Path::new(".") && self.folder().join(".pipeline").is_dir() {
                return self.folder().into();
            }
            if p.starts_with("work")
                && p.components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
            {
                return self.folder().join(p);
            }
        }
        self.folder().join("work")
    }
    pub fn cache(&self) -> PathBuf {
        self.work().join(".pipeline")
    }
    pub fn start_run(&mut self) {
        if self.cache().exists() {
            self.extra.insert(
                "workspace_relative".into(),
                json!(format!("work/run_{}", id())),
            );
        }
    }
    pub fn encoded(&self) -> Result<Vec<u8>> {
        validate(&self.cues)?;
        let mut p = serde_json::to_value(self)?;
        if self.video.is_absolute() {
            let base = self.folder();
            let common = base
                .components()
                .zip(self.video.components())
                .take_while(|(a, b)| a == b)
                .count();
            if common >= 2 {
                let mut rel = PathBuf::new();
                for _ in base.components().skip(common) {
                    rel.push("..");
                }
                rel.extend(self.video.components().skip(common));
                p["video_relative"] = json!(rel);
            } else {
                p["video_relative"] = Value::Null;
            }
        }
        p["workspace"] = json!(self.work());
        let work = self.work();
        let relative = work.strip_prefix(self.folder())?;
        p["workspace_relative"] = if relative.as_os_str().is_empty() {
            json!(".")
        } else {
            json!(relative)
        };
        let speakers: BTreeMap<String, &str> = self
            .cues
            .iter()
            .filter(|c| !c.speaker.is_empty())
            .map(|c| (ms(c.start).to_string(), c.speaker.as_str()))
            .collect();
        p["editor"]["rust_speakers"] = json!(speakers);
        let estimated: Vec<_> = self
            .cues
            .iter()
            .filter(|c| c.estimated)
            .map(|c| ms(c.start))
            .collect();
        if !estimated.is_empty() {
            p["editor"]["rust_estimated"] = json!(estimated);
        } else if let Some(editor) = p["editor"].as_object_mut() {
            editor.remove("rust_estimated");
        }
        Ok(serde_json::to_vec(&p)?)
    }
    pub fn save(&self) -> Result<()> {
        atomic(&self.path, &self.encoded()?)
    }
    pub fn snapshot(&self, reason: &str) -> Result<()> {
        use sha2::{Digest, Sha256};
        if !self.path.is_file() {
            return Ok(());
        }
        let hash = format!(
            "{:x}",
            Sha256::digest(self.path.file_name().unwrap().to_string_lossy().as_bytes())
        );
        let dir = self.folder().join(".history").join(&hash[..16]);
        let now = chrono::Utc::now().timestamp_micros();
        let file = dir.join(format!("{now:020}_{}.yingziproj", id()));
        let data = fs::read(&self.path)?;
        if reason == "自动保存前" {
            if let Some(old) = self.versions().first().and_then(|p| read_json(p).ok()) {
                let mut a = old;
                let mut b = read_json(&self.path)?;
                for d in [&mut a, &mut b] {
                    if let Some(m) = d.as_object_mut() {
                        m.remove("editor");
                    }
                }
                if a == b {
                    return Ok(());
                }
            }
        }
        atomic(&file, &data)?;
        write_json(
            &file.with_extension("json"),
            &json!({"created":now as f64/1e6,"reason":reason,"cue_count":self.cues.len(),"digest":format!("{:x}",Sha256::digest(&data))}),
        )?;
        let mut versions = files(&dir)
            .into_iter()
            .filter(|p| ext(p) == "yingziproj" && p.is_file())
            .collect::<Vec<_>>();
        versions.sort();
        for old in versions.iter().rev().skip(30) {
            if old.file_name().unwrap().to_string_lossy().contains('_') {
                fs::remove_file(old)?;
                let _ = fs::remove_file(old.with_extension("json"));
            }
        }
        Ok(())
    }
    pub fn versions(&self) -> Vec<PathBuf> {
        use sha2::{Digest, Sha256};
        let hash = format!(
            "{:x}",
            Sha256::digest(self.path.file_name().unwrap().to_string_lossy().as_bytes())
        );
        let mut v = files(&self.folder().join(".history").join(&hash[..16]))
            .into_iter()
            .filter(|p| ext(p) == "yingziproj")
            .collect::<Vec<_>>();
        v.sort();
        v.reverse();
        v
    }
    pub fn clone_to(&self, root: &Path, title: &str) -> Result<Self> {
        let base = root.join("projects");
        fs::create_dir_all(&base)?;
        let tmp = tempfile::Builder::new()
            .prefix(".import-")
            .tempdir_in(&base)?;
        let title = safe(title);
        let folder = base.join(format!(
            "{}_{}",
            title.chars().take(48).collect::<String>(),
            id()
        ));
        let mut other = self.clone();
        other.path = folder.join(format!("{title}.yingziproj"));
        for k in ["workspace_relative", "workspace", "video_relative"] {
            other.extra.remove(k);
        }
        let work = self.work();
        let dest = tmp.path().join("work");
        // Copy only known files below the source project, never follow a directory junction.
        fn copy_file(from: &Path, to: &Path, base: &Path) -> Result<()> {
            if from.is_file() {
                ensure!(
                    !from.is_symlink() && from.canonicalize()?.starts_with(base.canonicalize()?),
                    "工程缓存路径越界"
                );
                fs::create_dir_all(to.parent().unwrap())?;
                fs::copy(from, to)?;
            }
            Ok(())
        }
        for file in ["audio.wav", "state.json", "segments.sqlite3"] {
            let file = Path::new(".pipeline").join(file);
            copy_file(&work.join(&file), &dest.join(file), self.folder())?;
        }
        for file in [
            "recognition.json",
            "original.srt",
            "translated.srt",
            "bilingual.srt",
            "bilingual.vtt",
            "run.log",
            "api-diagnostics.jsonl",
        ] {
            copy_file(&work.join(file), &dest.join(file), self.folder())?;
        }
        copy_file(
            &self.folder().join("cover.jpg"),
            &tmp.path().join("cover.jpg"),
            self.folder(),
        )?;
        atomic(
            &tmp.path().join(other.path.file_name().unwrap()),
            &other.encoded()?,
        )?;
        fs::rename(tmp.path(), &folder)?;
        Ok(other)
    }
}
pub fn library(root: &Path, trash: bool) -> Vec<PathBuf> {
    let mut dir = root.join("projects");
    if trash {
        dir.push(".trash");
    }
    let mut paths = Vec::new();
    for d in files(&dir) {
        if !d.is_dir()
            || d.is_symlink()
            || d.file_name().unwrap().to_string_lossy().starts_with('.')
        {
            continue;
        }
        paths.extend(
            files(&d)
                .into_iter()
                .filter(|p| ext(p) == "yingziproj" && !p.is_symlink()),
        );
    }
    paths.sort_by_cached_key(|p| std::cmp::Reverse(p.metadata().and_then(|m| m.modified()).ok()));
    paths
}
pub fn trash(root: &Path, path: &Path, restore: bool) -> Result<()> {
    let base = root.join("projects");
    let bin = base.join(".trash");
    let folder = path.parent().context("工程目录错误")?;
    ensure!(
        folder.parent() == Some(if restore { &bin } else { &base }) && !folder.is_symlink(),
        "只能移动工程库中的独立工程"
    );
    if !restore {
        for p in library(root, false) {
            if p != path {
                if p.parent() == Some(folder) {
                    bail!("该目录包含多个工程")
                }
                if let Ok(d) = Doc::load(&p) {
                    let inside = |p: &Path| {
                        p.starts_with(folder)
                            || p.canonicalize().ok().is_some_and(|q| {
                                folder.canonicalize().is_ok_and(|f| q.starts_with(f))
                            })
                    };
                    ensure!(
                        !inside(&d.video)
                            && !inside(&d.work())
                            && !d
                                .extra
                                .get("workspace")
                                .and_then(Value::as_str)
                                .is_some_and(|v| inside(Path::new(v))),
                        "另一个工程仍引用此文件夹的媒体或缓存"
                    );
                }
            }
        }
    }
    let dir = if restore { base } else { bin };
    fs::create_dir_all(&dir)?;
    let target = dir.join(folder.file_name().unwrap());
    ensure!(!target.exists(), "已有同名目录");
    crate::maintenance::relocate(folder, &target)
}
