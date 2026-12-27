use crate::{
    api::{self, Api, Global, Usage},
    doc::*,
    media::*,
    timeline::*,
};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::SystemTime,
};
pub type Progress = Arc<dyn Fn(f32, String) + Send + Sync>;
type Preview = Arc<dyn Fn(Vec<Cue>) + Send + Sync>;
#[derive(Clone)]
pub struct Runner {
    pub root: PathBuf,
    pub stop: Stop,
    pub engine: crate::inference::Engine,
    pub report: Progress,
    pub preview: Option<Preview>,
    pub usage: Arc<Mutex<Usage>>,
    pub config: Value,
}
impl Runner {
    pub fn new(root: &Path, report: Progress) -> Result<Self> {
        Ok(Self {
            root: root.into(),
            stop: stop_flag(),
            engine: Default::default(),
            report,
            preview: None,
            usage: Default::default(),
            config: api::settings(root)?,
        })
    }
    pub fn say(&self, n: f32, s: impl Into<String>) {
        (self.report)(n, s.into())
    }
    fn infer(&self, kind: &str, p: &Doc, req: Value) -> Result<Value> {
        let mut req = req;
        if matches!(kind, "asr" | "align") && !text(&self.config, "align_model").is_empty() {
            req["align_model"] = json!(api::model_path(&self.root, &self.config, "align_model"));
        }
        self.engine.infer(
            &self.root,
            &self.stop,
            kind,
            text(&p.options, "device"),
            req,
        )
    }
    fn speech(&self) -> Result<Api> {
        Api::new(&self.config, api::ASR, self.usage.clone())
    }
}
const BATCH: usize = 4;
const VAD_BLOCK: f64 = 300.;
type Group = Vec<(usize, Record)>;
#[derive(serde::Deserialize)]
struct Speech {
    text: String,
    language: String,
}

fn validate_alignment(r: &Record, words: &[Word], options: &Value) -> Result<()> {
    segment(
        &State {
            records: vec![Some(r.clone())],
            alignments: vec![Some(words.to_vec())],
            ..Default::default()
        },
        options,
    )?;
    Ok(())
}

/// Next full batch of recognized rows without timestamps, in index order.
/// Stop at the first unrecognized row so that batches match `align_missing`,
/// because padding within a batch can shift timestamps.
fn next_group(s: &State, from: &mut usize) -> Option<Group> {
    let mut group = Vec::with_capacity(BATCH);
    for i in *from..s.records.len() {
        let r = s.records[i].as_ref()?;
        if !spoken(&r.text) || s.alignments[i].is_some() {
            continue;
        }
        group.push((i, r.clone()));
        if group.len() == BATCH {
            *from = i + 1;
            return Some(group);
        }
    }
    None
}

pub fn track(p: &Doc) -> usize {
    number(&p.options, "track", 0.) as usize
}
pub fn identity(p: &Doc, root: &Path, config: &Value) -> Result<Value> {
    let m = p.video.metadata().context("找不到原媒体")?;
    let recog = if text(&p.options, "recognition_backend") == "online" {
        format!("online:{}", text(&config[api::ASR], "model"))
    } else {
        root.join("models/Qwen3-ASR-1.7B")
            .to_string_lossy()
            .into_owned()
    };
    let mut key = json!({"video":p.video,"size":m.len(),"mtime_ns":m.modified()?.duration_since(SystemTime::UNIX_EPOCH)?.as_nanos()as u64,"track":track(p),"language":p.options["language"],"context":text(&p.options,"context"),"asr_model":recog,"align_model":api::model_path(root,config,"align_model")});
    // Never combine partial results from an older inference engine with
    // the current alignment, including when transcripts came from an API.
    key["inference_backend"] = json!("native-v1");
    Ok(key)
}
fn matches_source(d: &Doc, f: &Value) -> bool {
    if f["track"] != track(d) as u64 {
        return false;
    }
    let stored = Path::new(text(f, "video"));
    if stored != d.video {
        return false;
    }
    if !d.video.is_file() {
        return true;
    }
    let Ok(m) = d.video.metadata() else {
        return false;
    };
    f["size"] == m.len()
        && m.modified()
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .is_some_and(|t| f["mtime_ns"] == t.as_nanos() as u64)
}
pub fn cached_audio(p: &Doc) -> Option<PathBuf> {
    let wav = p.cache().join("audio.wav");
    let meta = wav.metadata().ok()?;
    let state = read_json(&p.cache().join("state.json")).ok()?;
    (matches_source(p, &state["fingerprint"])
        && state["audio_size"] == meta.len()
        && wav_duration(&wav).is_ok())
    .then_some(wav)
}
pub fn resegment(p: &Doc) -> Result<Vec<Cue>> {
    let state: State = serde_json::from_value(
        read_json(&p.cache().join("state.json")).context("无可用对齐缓存")?,
    )?;
    ensure!(
        state.aligned_complete && matches_source(p, &state.fingerprint),
        "音轨或媒体已更改，或对齐尚未完成"
    );
    preserve(&p.cues, segment(&state, &p.options)?)
}
pub fn cache_copy(root: &Path, p: &Doc, stop: &Stop) -> Result<PathBuf> {
    if let Some(w) = cached_audio(p) {
        return Ok(w);
    }
    ensure!(p.video.is_file(), "原媒体和缓存音频均不可用");
    let dir = p.work().join(".preview");
    let path = dir.join("audio.wav");
    let meta = dir.join("info.json");
    let mut key = identity(p, root, &Value::Null)?;
    for k in ["language", "asr_model", "align_model", "context"] {
        key.as_object_mut().unwrap().remove(k);
    }
    if read_json(&meta).ok().as_ref() == Some(&key) && wav_duration(&path).is_ok() {
        return Ok(path);
    }
    extract(root, &p.video, track(p), &path, stop)?;
    write_json(&meta, &key)?;
    Ok(path)
}

struct Journal(Connection);
impl Journal {
    fn open(dir: &Path, s: &mut State) -> Result<Self> {
        let db = Connection::open(dir.join("segments.sqlite3"))?;
        db.execute_batch("PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS saved(stage TEXT,idx INTEGER,data TEXT,PRIMARY KEY(stage,idx));")?;
        let key = serde_json::to_string(&(&s.fingerprint, &s.spans))?;
        let stored = db.query_row("SELECT data FROM saved WHERE stage='identity'", [], |row| {
            row.get::<_, String>(0)
        });
        if stored.as_ref().ok() != Some(&key) {
            db.execute_batch("BEGIN IMMEDIATE; DELETE FROM saved;")?;
            db.execute("INSERT INTO saved VALUES ('identity',0,?1)", [key])?;
            db.execute_batch("COMMIT;")?;
        } else {
            let mut st = db.prepare("SELECT stage,idx,data FROM saved WHERE stage!='identity'")?;
            let mut rows = st.query([])?;
            while let Some(row) = rows.next()? {
                let i: usize = row.get(1)?;
                ensure!(i < s.spans.len(), "缓存序号无效");
                let data: String = row.get(2)?;
                match row.get::<_, String>(0)?.as_str() {
                    "rec" => s.records[i] = Some(serde_json::from_str(&data)?),
                    "align" => s.alignments[i] = Some(serde_json::from_str(&data)?),
                    "estimate" if !s.estimated.contains(&i) => s.estimated.push(i),
                    _ => {}
                }
            }
        }
        Ok(Self(db))
    }
    fn put(&self, stage: &str, i: usize, v: &impl serde::Serialize) -> Result<()> {
        self.0.execute(
            "INSERT OR REPLACE INTO saved VALUES (?1,?2,?3)",
            params![stage, i, serde_json::to_string(v)?],
        )?;
        Ok(())
    }
}
fn parallel<T: Send>(
    items: &[usize],
    workers: usize,
    stop: &Stop,
    run: impl Fn(usize) -> Result<T> + Sync,
    mut consume: impl FnMut(usize, Result<T>) -> Result<()>,
) -> Result<()> {
    let pos = AtomicUsize::new(0);
    let abort = stop_flag();
    thread::scope(|scope| {
        let (tx, rx) = mpsc::channel();
        for _ in 0..workers.min(items.len()) {
            let (tx, pos, abort, run) = (tx.clone(), &pos, abort.clone(), &run);
            scope.spawn(move || {
                while check(stop).is_ok() && check(&abort).is_ok() {
                    let Some(&i) = items.get(pos.fetch_add(1, Ordering::Relaxed)) else {
                        break;
                    };
                    let res = run(i);
                    if res.as_ref().is_err_and(|e| e.is::<Global>()) {
                        abort.store(true, Ordering::Relaxed);
                    }
                    if tx.send((i, res)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        let mut failure = None;
        for (i, res) in rx {
            if let Err(err) = consume(i, res) {
                abort.store(true, Ordering::Relaxed);
                failure.get_or_insert(err);
            }
        }
        if let Some(err) = failure {
            return Err(err);
        }
        check(stop)
    })
}
impl Runner {
    fn analyse(&self, p: &Doc, wav: &Path, duration: f64) -> Result<Vec<(f64, f64)>> {
        self.say(0.06, "正在检测人声");
        let mut spans: Vec<(f64, f64)> = Vec::new();
        let mut base = 0.;
        while base < duration {
            // The worker scans up to four blocks at once.
            let blocks: Vec<_> = (0..4)
                .map(|i| base + VAD_BLOCK * i as f64)
                .take_while(|&start| start < duration)
                .map(|start| (start, (start + VAD_BLOCK).min(duration)))
                .collect();
            let result: Vec<Vec<(f64, f64)>> = serde_json::from_value(self.infer(
                "vad",
                p,
                json!({"wav":wav,"ranges":blocks}),
            )?)?;
            ensure!(result.len() == blocks.len(), "人声检测结果不完整");
            let mut end = base;
            for ((start, stop), found) in blocks.into_iter().zip(result) {
                for (a, b) in found {
                    let (a, b) = (a + start, (b + start).min(duration));
                    if let Some(prev) = spans.last_mut() {
                        if a - prev.1 < 0.7 && b - prev.0 <= 24. {
                            prev.1 = b;
                            continue;
                        }
                    }
                    spans.push((a, b));
                }
                end = stop;
            }
            base = end;
            self.say(
                0.06 + 0.07 * (base / duration) as f32,
                format!("检测人声  {} / {}", stamp(end), stamp(duration)),
            );
        }
        ensure!(!spans.is_empty(), "此音轨没有检测到人声");
        Ok(spans)
    }
    fn recognize(
        &self,
        p: &Doc,
        s: &mut State,
        db: &Journal,
        wav: &Path,
        local_fallback: bool,
    ) -> Result<()> {
        let missing: Vec<_> = s
            .records
            .iter()
            .enumerate()
            .filter(|(_, r)| r.is_none())
            .map(|(i, _)| i)
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        let mut done = s.spans.len() - missing.len();
        let spans = &s.spans.clone();
        let mut failed = Vec::new();
        let mut put = |s: &mut State, i: usize, data: (String, String)| -> Result<()> {
            let (start, end) = spans[i];
            let r = Record {
                start,
                end,
                text: data.0,
                language: data.1,
            };
            db.put("rec", i, &r)?;
            s.records[i] = Some(r);
            done += 1;
            self.say(
                0.14 + 0.45 * done as f32 / spans.len() as f32,
                format!("识别语音  {done} / {}", spans.len()),
            );
            Ok(())
        };
        if text(&p.options, "recognition_backend") == "online" && !local_fallback {
            let api = self.speech()?;
            let mut last = String::new();
            // Align finished rows while waiting for the network. This thread
            // stays the only writer, so a paid transcript is stored before
            // it is queued. Whatever is left over goes to align_missing.
            thread::scope(|scope| -> Result<()> {
                let (groups, queue) = mpsc::channel::<Group>();
                let (sender, aligned) = mpsc::channel();
                let finish = stop_flag();
                let halt = finish.clone();
                scope.spawn(move || self.align_ahead(p, wav, &halt, queue, sender));
                let store = |s: &mut State, (i, words): (usize, Vec<Word>)| -> Result<()> {
                    db.put("align", i, &words)?;
                    s.alignments[i] = Some(words);
                    Ok(())
                };
                let mut queued = 0;
                let mut run = || -> Result<()> {
                    for attempt in 0..2 {
                        let work = if attempt == 0 {
                            missing.clone()
                        } else {
                            std::mem::take(&mut failed)
                        };
                        if work.is_empty() {
                            break;
                        }
                        parallel(
                            &work,
                            api.parallel,
                            &self.stop,
                            |i| api.speech(wav, spans[i].0, spans[i].1, &p.options, &self.stop),
                            |i, res| match res {
                                Ok(data) => {
                                    put(s, i, data)?;
                                    while let Some(group) = next_group(s, &mut queued) {
                                        let _ = groups.send(group);
                                    }
                                    aligned.try_iter().try_for_each(|row| store(s, row))
                                }
                                Err(e) if e.is::<Global>() => Err(e),
                                Err(e) => {
                                    failed.push(i);
                                    last = e.to_string();
                                    Ok(())
                                }
                            },
                        )?;
                    }
                    Ok(())
                };
                let result = run();
                // Wait only for the batch in progress and keep its result.
                finish.store(true, Ordering::Relaxed);
                drop(groups);
                aligned.iter().try_for_each(|row| store(s, row))?;
                result
            })?;
            ensure!(
                failed.is_empty(),
                "{} 个片段待重试，其他片段已保存。可继续处理或在本机补识别。{last}",
                failed.len()
            );
        } else {
            for ids in missing.chunks(BATCH) {
                let ranges: Vec<_> = ids.iter().map(|&i| spans[i]).collect();
                for (&i, row) in ids.iter().zip(self.transcribe(p, wav, &ranges)?) {
                    put(s, i, (row.text, row.language))?;
                }
            }
        }
        Ok(())
    }

    fn transcribe(&self, p: &Doc, wav: &Path, rows: &[(f64, f64)]) -> Result<Vec<Speech>> {
        let data = self.infer(
            "asr",
            p,
            json!({"wav":wav,"rows":rows,
            "language":p.options["language"],"context":text(&p.options,"context")}),
        )?;
        let result: Vec<Speech> = serde_json::from_value(data)?;
        ensure!(result.len() == rows.len(), "识别返回的片段数量不完整");
        Ok(result)
    }

    fn align(&self, p: &Doc, wav: &Path, rows: &[&Record]) -> Result<Vec<Vec<Word>>> {
        let data = self.infer("align", p, json!({"wav":wav,"rows":rows}))?;
        let words: Vec<Vec<Word>> = serde_json::from_value(data)?;
        ensure!(words.len() == rows.len(), "对齐返回的片段数量不完整");
        Ok(words)
    }

    /// Best effort. Errors and invalid rows are retried and reported by `align_missing`.
    fn align_ahead(
        &self,
        p: &Doc,
        wav: &Path,
        finish: &Stop,
        queue: mpsc::Receiver<Group>,
        done: mpsc::Sender<(usize, Vec<Word>)>,
    ) {
        for group in queue {
            if check(finish).is_err() {
                return;
            }
            let rows: Vec<_> = group.iter().map(|(_, r)| r).collect();
            let Ok(result) = self.align(p, wav, &rows) else {
                return;
            };
            for ((i, r), words) in group.iter().zip(result) {
                if validate_alignment(r, &words, &p.options).is_ok()
                    && done.send((*i, words)).is_err()
                {
                    return;
                }
            }
        }
    }

    fn align_missing(&self, p: &Doc, s: &mut State, db: &Journal, wav: &Path) -> Result<()> {
        let mut missing = vec![];
        for (i, record) in s.records.iter().enumerate() {
            let r = record.as_ref().context("识别不完整")?;
            if spoken(&r.text) && s.alignments[i].is_none() {
                missing.push((i, r));
            }
        }
        let mut last_preview = None;
        for group in missing.chunks(BATCH) {
            let rows = group.iter().map(|(_, r)| *r).collect::<Vec<_>>();
            let n = group[0].0 + 1;
            self.say(
                0.6 + 0.2 * n as f32 / s.records.len() as f32,
                format!("对齐时间轴  {n} / {}", s.records.len()),
            );
            let mut results = match self.align(p, wav, &rows) {
                Ok(words) => words.into_iter(),
                Err(_) if rows.len() > 1 => {
                    check(&self.stop)?;
                    Vec::new().into_iter()
                }
                Err(err) => return Err(err),
            };
            for &(i, r) in group {
                let valid = |words: &[Word]| {
                    validate_alignment(r, words, &p.options)
                        .with_context(|| format!("第 {} 段对齐无效", i + 1))
                };
                let words = match results.next() {
                    Some(words) if valid(&words).is_ok() => words,
                    result => {
                        let retry = match result {
                            Some(words) if rows.len() == 1 => words,
                            _ => self.align(p, wav, &[r])?.remove(0),
                        };
                        if valid(&retry).is_ok() {
                            retry
                        } else {
                            // One unusable result must not block the rest. The
                            // cues are marked so that their times get checked.
                            let words = estimate(r);
                            valid(&words)?;
                            db.put("estimate", i, &true)?;
                            if !s.estimated.contains(&i) {
                                s.estimated.push(i);
                            }
                            words
                        }
                    }
                };
                db.put("align", i, &words)?;
                s.alignments[i] = Some(words);
            }
            if let Some(preview) = &self.preview {
                if last_preview.is_none_or(|t: std::time::Instant| t.elapsed().as_secs() >= 1) {
                    let n = s
                        .records
                        .iter()
                        .zip(&s.alignments)
                        .take_while(|(r, a)| {
                            a.is_some() || r.as_ref().is_some_and(|r| !spoken(&r.text))
                        })
                        .count();
                    let partial = State {
                        records: s.records[..n].to_vec(),
                        alignments: s.alignments[..n].to_vec(),
                        ..Default::default()
                    };
                    if let Ok(cues) = segment(&partial, &p.options) {
                        preview(cues);
                    }
                    last_preview = Some(std::time::Instant::now());
                }
            }
        }
        Ok(())
    }

    pub fn generate(&self, p: &mut Doc, resume: bool, local_fallback: bool) -> Result<()> {
        let online = text(&p.options, "recognition_backend") == "online";

        let identity = identity(p, &self.root, &self.config)?;
        if !resume {
            p.snapshot("重新生成前")?;
            p.start_run();
        }
        let dir = p.cache();
        fs::create_dir_all(&dir)?;
        let file = dir.join("state.json");
        let wav = dir.join("audio.wav");
        ensure!(
            !resume || file.is_file() || !online || local_fallback,
            "未找到上次的识别检查点，已停止在线请求。请检查工程缓存，或确认重新生成。"
        );
        let mut s = if resume && file.is_file() {
            let mut v = read_json(&file)?;
            if v["spans"].is_null() {
                v["spans"] = json!([]);
            }
            let st: State = serde_json::from_value(v)?;
            ensure!(
                st.fingerprint == identity,
                "源文件、音轨、语言、提示词或识别模型已更改，不能继续旧缓存"
            );
            st
        } else {
            State {
                version: 1,
                fingerprint: identity,
                ..Default::default()
            }
        };
        if flag(&p.options, "bilingual", false) && text(&p.options, "language") != "Chinese" {
            if text(&p.options, "translation_backend") == "online" {
                Api::new(&self.config, api::LLM, self.usage.clone())
                    .context("翻译接口未配置完整，已在识别前停止。请检查服务设置或只生成原文")?;
            } else {
                api::check_local(&self.root, &self.config)?;
            }
        }
        if online
            && !local_fallback
            && (s.spans.is_empty() || s.records.iter().any(Option::is_none))
        {
            self.speech()?;
        }
        let needs_model = s.spans.is_empty()
            || s.records.iter().any(Option::is_none)
            || s.alignments
                .iter()
                .zip(&s.records)
                .any(|(a, r)| a.is_none() && r.as_ref().is_some_and(|x| spoken(&x.text)));
        if needs_model {
            crate::inference::ensure_ready(&self.root)?;
            ensure!(
                api::model_path(&self.root, &self.config, "align_model")
                    .join("config.json")
                    .is_file(),
                "请先在模型管理中安装对齐模型"
            );
            if (!online || local_fallback)
                && (s.spans.is_empty() || s.records.iter().any(Option::is_none))
            {
                ensure!(
                    self.root.join("models/Qwen3-ASR-1.7B").is_dir(),
                    "请先在模型管理中安装本机识别模型"
                );
            }
        }
        ensure!(
            s.spans.len() == s.records.len() && s.records.len() == s.alignments.len(),
            "缓存片段数不匹配"
        );
        for key in ["asr_model", "align_model", "translation_model"] {
            p.options[key] = json!(api::model_path(&self.root, &self.config, key));
        }
        p.status = "recognizing".into();
        p.save()?;
        if !wav.is_file() || wav.metadata()?.len() != s.audio_size || wav_duration(&wav).is_err() {
            self.say(0.02, "提取音频");
            (s.duration, s.audio_size) = thread::scope(|scope| -> Result<_> {
                let warm = s
                    .spans
                    .is_empty()
                    .then(|| scope.spawn(|| self.infer("warm", p, json!({}))));
                let audio = extract(&self.root, &p.video, track(p), &wav, &self.stop)?;
                if let Some(handle) = warm {
                    handle
                        .join()
                        .map_err(|_| anyhow::anyhow!("模型预热中断"))??;
                }
                Ok(audio)
            })?;
        }
        if s.spans.is_empty() {
            s.spans = self.analyse(p, &wav, s.duration)?;
            s.records = vec![None; s.spans.len()];
            s.alignments = vec![None; s.spans.len()];
        }
        write_json(&file, &s)?;
        let db = Journal::open(&dir, &mut s)?;
        self.say(0.14, "准备语音识别");
        let r = self.recognize(p, &mut s, &db, &wav, local_fallback);
        write_json(&file, &s)?;
        r?;
        s.recognition_complete = true;
        if local_fallback {
            p.options["local_fallback_used"] = json!(true);
        }
        write_json(&file, &s)?;
        write_json(
            &p.work().join("recognition.json"),
            &json!({"video":p.video,"duration":s.duration,"records":s.records,"backend":if online{"online"}else{"qwen"},"local_fallback":local_fallback}),
        )?;
        p.status = "aligning".into();
        p.save()?;
        self.align_missing(p, &mut s, &db, &wav)?;
        let mut cues = segment(&s, &p.options)?;
        for c in &mut cues {
            if let Some(old) = p.cues.iter().find(|x| {
                x.start == c.start && x.end == c.end && x.language == c.language && x.text == c.text
            }) {
                *c = old.clone();
            }
        }
        s.aligned_complete = true;
        write_json(&file, &s)?;
        p.cues = cues;
        p.status = "complete".into();
        p.save()?;
        crate::formats::export(p, &p.cues, "original", &p.work().join("original.srt"))?;
        if flag(&p.options, "bilingual", false) && p.cues.iter().any(Cue::pending) {
            self.translate(p, &[], false)?;
        }
        Ok(())
    }
    pub fn rerun(&self, p: &Doc, ids: &[usize], online: bool) -> Result<Vec<Cue>> {
        let wav = cache_copy(&self.root, p, &self.stop)?;
        let mut result = p.cues.clone();
        let api = if online { Some(self.speech()?) } else { None };
        for (j, group) in ids.chunks(BATCH).enumerate() {
            self.say(
                (j * BATCH) as f32 / ids.len() as f32,
                format!("重新识别第 {} 条", group[0] + 1),
            );
            let mut rows = vec![];
            for &i in group {
                let c = result.get(i).context("所选字幕不存在")?;
                ensure!(
                    c.end - c.start <= 30.,
                    "第 {} 条超过 30 秒，请先拆分",
                    i + 1
                );
                rows.push((c.start, c.end));
            }
            let speech = if let Some(api) = &api {
                rows.iter()
                    .map(|&(a, b)| {
                        let (text, language) = api.speech(&wav, a, b, &p.options, &self.stop)?;
                        Ok(Speech { text, language })
                    })
                    .collect::<Result<Vec<_>>>()?
            } else {
                self.transcribe(p, &wav, &rows)?
            };
            for (&i, row) in group.iter().zip(speech) {
                let c = &mut result[i];
                if !row.text.trim().is_empty() {
                    c.set_source(row.text);
                    if c.language != row.language {
                        c.language = row.language;
                        c.translation.clear();
                        c.reviewed = false;
                    }
                }
            }
        }

        validate(&result)?;
        Ok(result)
    }
    pub fn speakers(&self, p: &Doc, count: usize) -> Result<Vec<Cue>> {
        self.say(0.1, "正在本机分析说话人特征");
        let wav = cache_copy(&self.root, p, &self.stop)?;
        let intervals = p.cues.iter().map(|c| (c.start, c.end)).collect::<Vec<_>>();
        let groups: Vec<usize> = serde_json::from_value(self.infer(
            "speaker",
            p,
            json!({"intervals":intervals,"wav":wav,"count":count}),
        )?)?;
        ensure!(groups.len() == p.cues.len(), "说话人结果不完整");
        let mut cues = p.cues.clone();
        for (q, id) in cues.iter_mut().zip(groups) {
            q.speaker = format!("说话人 {}", id + 1);
        }
        Ok(cues)
    }
    pub fn translate(&self, p: &mut Doc, ids: &[usize], proof: bool) -> Result<()> {
        let online = text(&p.options, "translation_backend") == "online";
        let rows: Vec<usize> = if ids.is_empty() {
            (0..p.cues.len())
                .filter(|&i| proof || p.cues[i].pending())
                .collect()
        } else {
            ids.iter()
                .copied()
                .filter(|&i| proof || matches!(p.cues[i].language.as_str(), "English" | "Japanese"))
                .collect()
        };
        ensure!(!rows.is_empty(), "没有需要处理的字幕");
        self.say(0.02, "正在准备语言模型");
        let api = if online {
            Api::new(&self.config, api::LLM, self.usage.clone())?
        } else {
            self.engine.release();
            Api::local(
                &self.root,
                &self.config,
                text(&p.options, "device"),
                &self.stop,
                self.usage.clone(),
            )?
        };
        if !proof {
            p.snapshot("翻译前")?;
            p.status = "translating".into();
            p.save()?;
        }
        let original = p.cues.clone();
        let opts = p.options.clone();
        let mut groups: Vec<Vec<usize>> = vec![];
        for &i in &rows {
            if groups.last().is_none_or(|g| {
                g.len() == api.batch
                    || g.last() != i.checked_sub(1).as_ref()
                    || original[i].start - original[*g.last().unwrap()].end > 3.
            }) {
                groups.push(vec![]);
            }
            groups.last_mut().unwrap().push(i);
        }
        let mut done = 0;
        let mut retry = Vec::new();
        for pass in 0..2 {
            let work: Vec<_> = (0..groups.len()).collect();
            parallel(
                &work,
                api.parallel,
                &self.stop,
                |i| api.chat(&original, &groups[i], &opts, proof, &self.stop),
                |i, r| {
                    match r {
                        Ok(map) => {
                            for (idx, value) in map {
                                let c = &mut p.cues[idx];
                                if proof {
                                    c.set_source(value);
                                } else {
                                    c.translation = value;
                                    c.translation_error.clear();
                                    c.reviewed = false;
                                }
                                done += 1;
                            }
                        }
                        Err(e) if e.is::<Global>() => return Err(e),
                        Err(_) if pass == 0 => {
                            retry.extend(groups[i].iter().map(|&j| vec![j]));
                            return Ok(());
                        }
                        Err(e) if proof => return Err(e),
                        Err(e) => {
                            let c = &mut p.cues[groups[i][0]];
                            c.translation_error = e.to_string();
                            c.reviewed = false;
                            done += 1;
                        }
                    }
                    if !proof {
                        p.save()?;
                        if let Some(preview) = &self.preview {
                            preview(p.cues.clone());
                        }
                    }
                    self.say(
                        done as f32 / rows.len() as f32,
                        format!(
                            "{}  {done} / {}",
                            if proof { "AI 校对" } else { "翻译" },
                            rows.len()
                        ),
                    );
                    Ok(())
                },
            )?;
            if retry.is_empty() {
                break;
            }
            groups = std::mem::take(&mut retry);
        }
        if !proof {
            p.status = if p.cues.iter().any(Cue::pending) {
                "translation_partial"
            } else {
                "complete"
            }
            .into();
            p.save()?;
            if p.status == "complete" {
                for (mode, ext) in [
                    ("translated", "srt"),
                    ("bilingual", "srt"),
                    ("bilingual", "vtt"),
                ] {
                    crate::formats::export(
                        p,
                        &p.cues,
                        mode,
                        &p.work().join(format!("{mode}.{ext}")),
                    )?;
                }
            }
        }
        Ok(())
    }
}

#[test]
fn early_alignment_keeps_batch_boundaries() {
    let row = |text: &str| {
        Some(Record {
            text: text.into(),
            ..Default::default()
        })
    };
    let mut s = State {
        records: vec![row("a"); 11],
        alignments: vec![None; 11],
        ..Default::default()
    };
    s.records[2] = row(" ");
    s.records[6] = None;
    let ids = |g: Option<Group>| g.map(|g| g.iter().map(|(i, _)| *i).collect::<Vec<_>>());
    let mut from = 0;
    assert_eq!(ids(next_group(&s, &mut from)), Some(vec![0, 1, 3, 4]));
    // Later rows wait for the gap, so a retry cannot change the grouping.
    assert_eq!(ids(next_group(&s, &mut from)), None);
    s.records[6] = row("a");
    assert_eq!(ids(next_group(&s, &mut from)), Some(vec![5, 6, 7, 8]));
    // A partial batch is left to align_missing.
    assert_eq!(ids(next_group(&s, &mut from)), None);
}

#[test]
fn journal_recovers_unsnapshotted_segments() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut state = State {
        fingerprint: json!({"size":1}),
        spans: vec![(0., 1.)],
        records: vec![None],
        alignments: vec![None],
        ..Default::default()
    };
    let mut changed = state.clone();
    let db = Journal::open(tmp.path(), &mut state)?;
    db.put(
        "rec",
        0,
        &Record {
            start: 0.,
            end: 1.,
            language: "English".into(),
            text: "Recovered".into(),
        },
    )?;
    drop(db);
    drop(Journal::open(tmp.path(), &mut state)?);
    assert_eq!(state.records[0].as_ref().unwrap().text, "Recovered");
    changed.fingerprint["size"] = json!(2);
    drop(Journal::open(tmp.path(), &mut changed)?);
    assert!(changed.records[0].is_none());
    Ok(())
}
