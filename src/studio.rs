use crate::{
    api::{self, Usage},
    doc::*,
    formats,
    media::*,
    pipeline::*,
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::{BTreeSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, PartialEq, Debug)]
pub enum Page {
    Home,
    Editor,
    Queue,
    Settings,
}
#[derive(Clone, PartialEq, Debug)]
pub enum Dialog {
    Closed,
    Diff,
    Split,
    Replace,
    History,
    Cache,
    Regenerate,
    Trash,
    Relink,
    Name,
    Clip,
}
pub struct Change {
    pub at: usize,
    pub old: Vec<Cue>,
    pub new: Vec<Cue>,
}
impl Change {
    pub fn make(a: &[Cue], b: &[Cue]) -> Self {
        let at = a.iter().zip(b).take_while(|(x, y)| x == y).count();
        let tail = a[at..]
            .iter()
            .rev()
            .zip(b[at..].iter().rev())
            .take_while(|(x, y)| x == y)
            .count();
        Self {
            at,
            old: a[at..a.len() - tail].to_vec(),
            new: b[at..b.len() - tail].to_vec(),
        }
    }
}
pub struct Card {
    pub media: PathBuf,
    pub path: PathBuf,
    pub label: String,
    pub missing: bool,
    pub count: usize,
    pub time: String,
    pub detail: String,
}
pub struct Batch {
    pub media: PathBuf,
    pub project: Option<PathBuf>,
    pub status: String,
}
pub struct Draft {
    pub index: usize,
    pub cue: Cue,
    pub start: String,
    pub end: String,
}
pub enum Action {
    Generate(bool, bool),
    Translate(Vec<usize>),
    Proof(Vec<usize>),
    Asr(Vec<usize>, bool),
    Speakers(usize),
    Rebuild,
    Export(Export, PathBuf),
    Prepare,
}
pub enum Response {
    Progress(f32, String),
    Partial(Vec<Cue>),
    Done(Result<Outcome>),
}
pub enum Outcome {
    Reload,
    Notice(String),
    Preview(Vec<Cue>),
    Created(String, Option<String>),
    Prepared(PathBuf),
}
pub struct Active {
    pub rx: mpsc::Receiver<Response>,
    pub stop: Stop,
    pub usage: Arc<Mutex<Usage>>,
    pub since: Instant,
    /// Start of the current progress range. Exporting begins a new one.
    pub stage: Instant,
    pub progress: f32,
    pub message: String,
    pub batch: Option<usize>,
    pub writes: bool,
}
pub struct Studio {
    pub home_index: usize,
    pub home_filter: usize,
    pub sort: usize,
    pub collapsed: bool,
    pub expanded: bool,
    pub show_wave: bool,
    pub preview_height: f32,
    pub blank: bool,
    pub rename_project: bool,
    pub covers: std::collections::HashMap<PathBuf, eframe::egui::TextureHandle>,
    pub cover_rx: Option<mpsc::Receiver<(PathBuf, eframe::egui::ColorImage)>>,
    pub root: PathBuf,
    pub engine: crate::inference::Engine,
    pub doc: Option<Doc>,
    pub cards: Vec<Card>,
    pub page: Page,
    pub dialog: Dialog,
    pub tab: usize,
    pub settings: Value,
    pub keys: [String; 2],
    pub opts: Value,
    pub queue_opts: Value,
    pub player: Player,
    pub audio: Option<PathBuf>,
    pub dirty: Option<Instant>,
    pub save_task: Option<thread::JoinHandle<Result<()>>>,
    pub last_snapshot: Instant,
    pub undo: VecDeque<Change>,
    pub redo: Vec<Change>,
    pub selected: BTreeSet<usize>,
    pub anchor: usize,
    pub row: usize,
    pub scroll: bool,
    pub query: String,
    pub filter: usize,
    pub matches: Vec<usize>,
    pub search: String,
    pub trash: bool,
    pub draft: Option<Draft>,
    pub wave: Vec<f32>,
    pub wave_window: (f64, f64),
    pub drag: Option<(bool, f64)>,
    pub loop_cue: bool,
    pub advance: bool,
    pub log: VecDeque<String>,
    pub pending: Vec<Cue>,
    pub historical: Option<Doc>,
    pub split_at: f64,
    pub split_pos: usize,
    pub inbox_check: Instant,
    pub message: String,
    pub error: bool,
    pub last_usage: Usage,
    pub active: Option<Active>,
    pub jobs: Vec<Batch>,
    pub running: bool,
    pub batch_format: String,
    pub preview: bool,
    pub replace: [String; 2],
    pub regex: bool,
    pub translated: bool,
    pub selection_only: bool,
    pub rename: String,
    pub speaker: String,
    pub speakers: usize,
    pub clip: [f64; 2],
    pub pad: f64,
    pub format: String,
    pub burn: bool,
    pub sidecar: bool,
    pub mode: String,
    pub strip: Option<crate::strip::Strip>,
    pub prior_doc: Option<Doc>,
    pub versions: Vec<PathBuf>,
    pub cache_files: Vec<(PathBuf, u64)>,
    pub cache_index: usize,
    pub target: PathBuf,
    pub last_output: Option<PathBuf>,
    pub show_search: bool,
    pub screenshot: Option<(PathBuf, usize)>,
    pub temporary: Option<tempfile::TempDir>,
}
fn initial(v: &Value) -> Value {
    let bilingual = matches!(text(v, "installation_profile"), "online" | "local");
    json!({"language":"","track":0,"segmentation_mode":"smart","max_chars":30,"device":if text(v,"installation_device")=="cpu"{"cpu"}else{"auto"},
        "translation_backend":if text(v,"translation_backend")=="online"{"online"}else{"local"},
        "recognition_backend":if text(v,"recognition_backend")=="online"{"online"}else{"local"},
        "context":"","bilingual":bilingual,"export_mode":if bilingual{"bilingual"}else{"original"},"subtitle_style":{},"video_export":{"rate_mode":"source","encoder":"auto","codec":"h264","resolution":"original"}})
}
impl Studio {
    pub fn new(root: PathBuf) -> Self {
        let settings = api::settings(&root);
        let err = settings.as_ref().err().map(ToString::to_string);
        let settings = settings.unwrap_or_else(|_| json!({}));
        let mut s = Self {
            home_index: 0,
            home_filter: 0,
            sort: 0,
            collapsed: false,
            expanded: false,
            show_wave: false,
            preview_height: 0.,
            blank: false,
            rename_project: false,
            covers: Default::default(),
            cover_rx: None,
            player: Player::new(&root),
            root,
            engine: Default::default(),
            doc: None,
            cards: vec![],
            page: Page::Home,
            dialog: Dialog::Closed,
            tab: 0,
            opts: initial(&settings),
            queue_opts: initial(&settings),
            settings,
            keys: Default::default(),
            audio: None,
            dirty: None,
            save_task: None,
            last_snapshot: Instant::now() - Duration::from_secs(301),
            undo: VecDeque::new(),
            redo: vec![],
            selected: Default::default(),
            anchor: 0,
            row: 0,
            scroll: false,
            query: String::new(),
            filter: 0,
            matches: vec![],
            search: String::new(),
            trash: false,
            draft: None,
            wave: vec![],
            wave_window: (0., 1.),
            drag: None,
            loop_cue: false,
            advance: false,
            log: VecDeque::new(),
            pending: vec![],
            historical: None,
            split_at: 0.,
            split_pos: 0,
            inbox_check: Instant::now(),
            error: err.is_some(),
            message: err.unwrap_or_else(|| "准备就绪".into()),
            active: None,
            last_usage: Usage::default(),
            jobs: vec![],
            running: false,
            batch_format: "srt".into(),
            preview: false,
            replace: Default::default(),
            regex: false,
            translated: false,
            selection_only: false,
            rename: String::new(),
            speaker: String::new(),
            speakers: 2,
            clip: [0., 0.],
            pad: 0.5,
            format: "mp4".into(),
            burn: false,
            sidecar: false,
            mode: "original".into(),
            strip: None,
            prior_doc: None,
            versions: vec![],
            cache_files: vec![],
            cache_index: 0,
            target: PathBuf::new(),
            last_output: None,
            show_search: false,
            screenshot: None,
            temporary: None,
        };
        s.refresh();
        s
    }
    fn record(&mut self) {
        if self.log.len() >= 120 {
            self.log.pop_front();
        }
        self.log.push_back(format!(
            "{}   {}",
            chrono::Local::now().format("%H:%M:%S"),
            self.message
        ));
    }
    pub fn info(&mut self, s: impl Into<String>) {
        self.message = s.into();
        self.error = false;
        self.record();
    }
    pub fn fail(&mut self, e: impl std::fmt::Display) {
        self.message = format!("{e:#}");
        self.error = true;
        self.record();
    }
    pub fn refresh(&mut self) {
        self.cards = library(&self.root, self.trash)
            .into_iter()
            .map(|path| {
                let time = path
                    .metadata()
                    .and_then(|m| m.modified())
                    .map(|t| {
                        chrono::DateTime::<chrono::Local>::from(t)
                            .format("%m月%d日 %H:%M")
                            .to_string()
                    })
                    .unwrap_or_default();
                let mut card = Card {
                    media: PathBuf::new(),
                    label: name(&path),
                    time,
                    detail: "无法读取".into(),
                    missing: false,
                    count: 0,
                    path,
                };
                if let Ok(d) = Doc::load(&card.path) {
                    card.media = d.video.clone();
                    card.count = d.cues.len();
                    card.missing = !d.video.is_file() && !d.video.as_os_str().is_empty();
                    card.detail = if card.missing && d.cache().join("audio.wav").is_file() {
                        "缓存音频"
                    } else if card.missing {
                        "缺少媒体"
                    } else {
                        match d.status.as_str() {
                            "recognizing" | "aligning" => "待继续",
                            "draft" => {
                                if d.video.as_os_str().is_empty() {
                                    "待导入媒体"
                                } else {
                                    "待生成字幕"
                                }
                            }
                            "translation_partial" | "translating" => "待翻译",
                            _ => "可以继续编辑",
                        }
                    }
                    .into();
                    if card.detail == "可以继续编辑" && flag(&d.options, "bilingual", false) {
                        let pending = d.cues.iter().filter(|c| c.pending()).count();
                        if pending > 0 {
                            card.detail = format!("{pending} 条待翻译");
                        }
                    }
                }
                card
            })
            .collect();
        self.home_index = 0;
        let jobs = self
            .cards
            .iter()
            .filter(|x| !self.covers.contains_key(&x.path))
            .map(|x| (x.path.clone(), x.media.clone()))
            .collect::<Vec<_>>();
        let (tx, rx) = mpsc::channel();
        self.cover_rx = Some(rx);
        let root = self.root.clone();
        thread::spawn(move || {
            for (path, src) in jobs {
                let cover = path.parent().unwrap().join("cover.jpg");
                if !cover.exists() && (audio_only(&src) || !src.is_file() || !supported(&src)) {
                    continue;
                }
                let mut c = ff(&root);
                c.args(["-v", "error"]);
                if !cover.exists() {
                    c.args(["-ss", "0.5"]);
                }
                if let Ok(out) = c
                    .arg("-i")
                    .arg(if cover.exists() { &cover } else { &src })
                    .args([
                        "-map",
                        "0:V:0",
                        "-frames:v",
                        "1",
                        "-vf",
                        "scale=480:260:force_original_aspect_ratio=increase,crop=480:260",
                        "-pix_fmt",
                        "rgb24",
                        "-f",
                        "rawvideo",
                        "pipe:1",
                    ])
                    .output()
                {
                    if out.stdout.len() == 480 * 260 * 3
                        && tx
                            .send((
                                path,
                                eframe::egui::ColorImage::from_rgb([480, 260], &out.stdout),
                            ))
                            .is_err()
                    {
                        break;
                    }
                }
            }
        });
    }
    pub fn edited(&mut self) {
        if self.active.is_none() {
            self.dirty = Some(Instant::now());
        }
    }
    fn wait_save(&mut self) -> Result<()> {
        if let Some(task) = self.save_task.take() {
            if let Err(e) = task.join().map_err(|_| anyhow::anyhow!("保存线程异常"))? {
                self.dirty = Some(Instant::now());
                return Err(e);
            }
        }
        Ok(())
    }
    fn save_async(&mut self) -> Result<()> {
        if self.active.is_some() || self.dirty.is_none() || self.save_task.is_some() {
            return Ok(());
        }
        let Some(p) = &mut self.doc else {
            self.dirty = None;
            return Ok(());
        };
        p.editor["preview_collapsed"] = json!(self.collapsed);
        p.editor["position_ms"] = json!(ms(self.player.at));
        p.editor["selected_rows"] = json!(self.selected);
        p.editor["current_row"] = json!(self.row);
        if let Some(path) = &self.last_output {
            p.editor["last_export_target"] = json!(path);
        }
        p.editor["step"] = json!(self.tab);
        p.editor["search"] = json!(self.query);
        p.editor["quality_filter"] = json!(self.filter);
        p.editor["playback_rate"] = json!(self.player.speed);
        p.editor["auto_advance"] = json!(self.advance);
        p.options = self.opts.clone();
        p.options["export_mode"] = json!(self.mode);
        if !matches!(p.status.as_str(), "recognizing" | "aligning" | "draft") {
            p.status = "edited".into();
        }
        let saved = p.clone();
        let snapshot = self.last_snapshot.elapsed().as_secs() >= 300;
        if snapshot {
            self.last_snapshot = Instant::now();
        }
        self.dirty = None;
        self.save_task = Some(thread::spawn(move || {
            if snapshot {
                saved.snapshot("自动保存前")?;
            }
            saved.save()
        }));
        Ok(())
    }
    pub fn finish_draft(&mut self) -> Result<()> {
        if self.draft.is_some() {
            let saved = self.advance;
            self.advance = false;
            let result = self.commit();
            self.advance = saved;
            result?;
        }
        Ok(())
    }
    pub fn flush(&mut self) -> Result<()> {
        self.finish_draft()?;
        self.wait_save()?;
        self.save_async()?;
        self.wait_save()
    }
    pub fn switch(&mut self, page: Page) -> Result<()> {
        if page != Page::Editor {
            self.player.pause();
            self.flush()?;
        }
        if page == Page::Home {
            self.refresh();
        }
        self.page = page;
        Ok(())
    }
    pub fn import(&mut self, path: &Path) -> Result<()> {
        ensure!(self.active.is_none(), "请等当前任务结束");
        self.flush()?;
        match ext(path).as_str() {
            "yingziproj" | "json"
                if ext(path) == "yingziproj" || crate::maintenance::legacy(path) =>
            {
                let p = Doc::adopt(&self.root, path)?;
                self.open(p)
            }
            "srt" => {
                let (cues, notes) = formats::read_srt(path)?;
                let media = self.doc.as_ref().context("请先导入媒体")?.video.clone();
                ensure!(!media.as_os_str().is_empty(), "请先导入媒体，再导入 SRT");
                let mut p = Doc::create(&self.root, &media, self.opts.clone())?;
                p.options["language"] = json!(cues[0].language);
                p.cues = cues;
                p.status = "edited".into();
                p.options["export_mode"] = json!("original");
                p.save()?;
                let count = p.cues.len();
                self.open(p)?;
                if !notes.is_empty() {
                    // One entry, because the log only keeps the latest ones.
                    self.info(format!("SRT 修正\n{}", notes.join("\n")));
                    self.info(format!(
                        "已导入 {count} 条字幕，自动修正 {} 处，明细见日志",
                        notes.len()
                    ));
                }
                Ok(())
            }
            _ => {
                ensure!(
                    supported(path) && path.is_file(),
                    "请选择音视频、SRT 或 .yingziproj 文件"
                );
                probe(&self.root, path)?;
                let mut options = self.opts.clone();
                options["track"] = json!(0);
                options["speaker_colors"] = json!({});
                let p = if let Some(p) = self
                    .doc
                    .as_ref()
                    .filter(|p| p.video.as_os_str().is_empty() && p.status == "draft")
                {
                    let mut p = p.clone();
                    p.video = path.into();
                    p.options = options;
                    p.save()?;
                    p
                } else {
                    Doc::create(&self.root, path, options)?
                };
                self.open(p)
            }
        }
    }
    pub fn open(&mut self, d: Doc) -> Result<()> {
        self.flush()?;
        self.player = Player::new(&self.root);
        self.audio = cached_audio(&d);
        let path = if d.video.is_file() {
            Some(d.video.clone())
        } else {
            self.audio.clone()
        };
        self.opts = initial(&self.settings);
        for (k, v) in d.options.as_object().unwrap() {
            self.opts[k] = v.clone();
        }
        if d.options["segmentation_mode"].is_null() && d.options["max_chars"].is_number() {
            self.opts["segmentation_mode"] = json!("fixed");
        }
        for key in ["video_export", "subtitle_style", "speaker_colors"] {
            if !self.opts[key].is_object() {
                self.opts[key] = json!({});
            }
        }
        self.mode = text(&self.opts, "export_mode").to_owned();
        if !["original", "translated", "bilingual"].contains(&self.mode.as_str()) {
            self.mode = "original".into();
        }
        let mut error = None;
        if let Some(src) = path {
            if let Err(e) = self.player.open(&src, track(&d)) {
                error = Some(e);
            }
            self.player
                .seek(number(&d.editor, "position_ms", 0.) / 1000.);
        }
        self.player.speed = number(&d.editor, "playback_rate", 1.).clamp(0.5, 2.) as f32;
        self.advance = flag(&d.editor, "auto_advance", false);
        self.undo.clear();
        self.redo.clear();
        self.pending.clear();
        self.selected.clear();
        self.wave.clear();
        self.draft = None;
        self.last_output = d.editor["last_export_target"]
            .as_str()
            .filter(|p| !p.is_empty())
            .map(PathBuf::from);
        self.historical = None;
        self.loop_cue = false;
        self.filter = (number(&d.editor, "quality_filter", 0.) as usize).min(4);
        self.query = text(&d.editor, "search").into();
        self.show_wave = false;
        self.preview_height = 0.;
        self.collapsed = flag(&d.editor, "preview_collapsed", false);
        self.tab = if d.cues.is_empty() {
            0
        } else {
            (number(&d.editor, "step", 1.) as usize).min(2)
        };
        if let Some(rows) = d.editor["selected_rows"].as_array() {
            self.selected.extend(
                rows.iter()
                    .filter_map(Value::as_u64)
                    .map(|n| n as usize)
                    .filter(|&n| n < d.cues.len()),
            );
        }
        self.row = (d.editor["current_row"]
            .as_u64()
            .map(|n| n as usize)
            .or_else(|| self.selected.first().copied())
            .unwrap_or(0))
        .min(d.cues.len().saturating_sub(1));
        self.anchor = self.row;
        if !d.cues.is_empty() {
            self.selected.insert(self.row);
        }
        let status = if !d.video.is_file() {
            if self.audio.is_some() {
                "原媒体缺失，正在使用缓存音频，可继续校对和重新分段"
            } else {
                "原媒体缺失，可编辑和导出字幕"
            }
        } else {
            "工程已打开"
        };
        self.doc = Some(d);
        self.info(status);
        if let Some(e) = error {
            self.fail(e);
        }
        self.page = Page::Editor;
        self.dialog = Dialog::Closed;
        self.last_snapshot = Instant::now() - Duration::from_secs(301);
        self.refilter();
        self.waveform();
        self.scroll = true;
        Ok(())
    }
    pub fn cues(&self) -> &[Cue] {
        self.doc.as_ref().map(|p| p.cues.as_slice()).unwrap_or(&[])
    }
    pub fn refilter(&mut self) {
        let query = self.query.to_lowercase();
        self.matches = self
            .cues()
            .iter()
            .enumerate()
            .filter(|(i, c)| {
                let include = match self.filter {
                    1 => c.pending(),
                    2 => !c
                        .issues(i.checked_sub(1).and_then(|j| self.cues().get(j)))
                        .is_empty(),
                    3 => !c.reviewed,
                    4 => c.reviewed,
                    _ => true,
                };
                include
                    && (query.is_empty()
                        || c.text.to_lowercase().contains(&query)
                        || c.translation.to_lowercase().contains(&query)
                        || c.speaker.to_lowercase().contains(&query))
            })
            .map(|(i, _)| i)
            .collect();
        self.selected
            .retain(|r| self.matches.binary_search(r).is_ok());
    }
    pub fn rows(&self) -> Vec<usize> {
        self.selected.iter().copied().collect()
    }
    pub fn select(&mut self, i: usize, shift: bool, ctrl: bool, seek: bool) {
        if i >= self.cues().len() {
            return;
        }
        if let Err(e) = self.finish_draft() {
            self.fail(e);
            return;
        }
        if shift {
            self.selected = self
                .matches
                .iter()
                .copied()
                .filter(|r| (i.min(self.anchor)..=i.max(self.anchor)).contains(r))
                .collect();
        } else {
            if !ctrl {
                self.selected.clear();
            }
            if !self.selected.insert(i) && ctrl {
                self.selected.remove(&i);
            }
            self.anchor = i;
        }
        self.row = i;
        self.draft = None;
        self.show_wave = true;
        if seek {
            self.player.seek(self.cues()[i].start);
        }
        self.waveform();
        self.edited();
    }
    pub fn navigate(&mut self, next: bool) {
        let i = if next {
            self.matches.iter().find(|&&i| i > self.row)
        } else {
            self.matches.iter().rev().find(|&&i| i < self.row)
        };
        if let Some(&i) = i {
            self.select(i, false, false, true);
            self.scroll = true;
        }
    }
    pub fn waveform(&mut self) {
        self.wave.clear();
        if let Some(w) = &self.audio {
            let (a, b) = if let Some(q) = self.cues().get(self.row) {
                ((q.start - 2.).max(0.), (q.end + 2.).min(q.start + 90.))
            } else {
                (
                    self.player.at,
                    (self.player.at + 15.).min(self.player.info.duration),
                )
            };
            self.wave_window = (a, b);
            self.wave = peaks(w, a, b, 650).unwrap_or_default();
        }
    }
    pub fn apply(&mut self, rows: Vec<Cue>) -> Result<()> {
        ensure!(self.active.is_none(), "处理期间不可编辑");
        validate(&rows)?;
        let p = self.doc.as_mut().context("请先打开工程")?;
        if rows == p.cues {
            return Ok(());
        }
        let change = Change::make(&p.cues, &rows);
        if self.undo.len() >= 100 {
            self.undo.pop_front();
        }
        self.undo.push_back(change);
        self.redo.clear();
        p.cues = rows;
        self.after_edit();
        Ok(())
    }
    fn after_edit(&mut self) {
        let n = self.cues().len();
        self.row = self.row.min(n.saturating_sub(1));
        self.anchor = self.anchor.min(n.saturating_sub(1));
        self.selected.retain(|&i| i < n);
        if n > 0 && self.selected.is_empty() {
            self.selected.insert(self.row);
        }
        self.draft = None;
        self.refilter();
        self.waveform();
        self.edited();
    }
    pub fn undo(&mut self, redo: bool) {
        if self.active.is_some() {
            return;
        }
        if let Err(e) = self.finish_draft() {
            self.fail(e);
            return;
        }
        let Some(c) = (if redo {
            self.redo.pop()
        } else {
            self.undo.pop_back()
        }) else {
            return;
        };
        let p = self.doc.as_mut().unwrap();
        let (remove, insert) = if redo {
            (&c.old, &c.new)
        } else {
            (&c.new, &c.old)
        };
        p.cues
            .splice(c.at..c.at + remove.len(), insert.iter().cloned());
        if redo {
            self.undo.push_back(c)
        } else {
            self.redo.push(c)
        }
        self.after_edit();
    }
    pub fn draft(&mut self) {
        if self.draft.is_some() || self.busy() {
            return;
        }
        if let Some(q) = self.cues().get(self.row).cloned() {
            self.draft = Some(Draft {
                index: self.row,
                start: stamp(q.start),
                end: stamp(q.end),
                cue: q,
            });
            self.tab = 1;
        }
    }
    pub fn commit(&mut self) -> Result<()> {
        let d = self.draft.as_ref().context("没有要保存的编辑")?;
        let mut c = self.cues().to_vec();
        let old = &c[d.index];
        let mut q = d.cue.clone();
        q.start = parse_time(&d.start)?;
        q.end = parse_time(&d.end)?;
        if old.text != q.text && old.translation == q.translation {
            q.translation.clear();
        }
        if old.text != q.text || old.translation != q.translation {
            q.translation_error.clear();
        }
        if (old.start, old.end) != (q.start, q.end) {
            q.estimated = false;
        }
        if old != &q {
            q.reviewed = false;
        }
        c[d.index] = q;
        self.apply(c)?;
        self.draft = None;
        if self.advance {
            self.navigate(true);
        }
        Ok(())
    }
    pub fn review(&mut self, advance: bool) -> Result<()> {
        self.finish_draft()?;
        let mut c = self.cues().to_vec();
        let value = advance || !self.selected.iter().all(|&i| c[i].reviewed);
        for &i in &self.selected {
            c[i].reviewed = value;
        }
        self.apply(c)?;
        if advance {
            self.navigate(true);
        }
        Ok(())
    }
    pub fn merge(&mut self) -> Result<()> {
        let ids = self.rows();
        ensure!(
            ids.len() >= 2 && ids.windows(2).all(|p| p[1] == p[0] + 1),
            "请按 Shift 选择连续字幕"
        );
        let mut c = self.cues().to_vec();
        let i = ids[0];
        let end = *ids.last().unwrap();
        ensure!(
            c[i..=end].iter().all(|x| x.language == c[i].language),
            "不同语言请分别合并"
        );
        let txt = c[i..=end]
            .iter()
            .map(|q| q.text.as_str())
            .collect::<Vec<_>>()
            .join(if c[i].language == "English" { " " } else { "" });
        c[i].end = c[end].end;
        c[i].estimated = c[i..=end].iter().any(|q| q.estimated);
        c[i].set_source(txt);
        c.drain(i + 1..=end);
        self.apply(c)?;
        self.select(i, false, false, true);
        Ok(())
    }
    pub fn begin_split(&mut self) -> Result<()> {
        self.finish_draft()?;
        ensure!(self.selected.len() == 1, "请选择一条字幕");
        let q = self.cues().get(self.row).context("请选择字幕")?;
        let n = q.text.chars().count();
        ensure!(n > 1 && q.end - q.start > 0.1, "这条字幕过短，无法拆分");
        let t = if self.player.at >= q.start + 0.05 && self.player.at <= q.end - 0.05 {
            self.player.at
        } else {
            (q.start + q.end) / 2.
        };
        self.split_pos =
            (((t - q.start) / (q.end - q.start) * n as f64).round() as usize).clamp(1, n - 1);
        self.split_at = sec(ms(t));
        self.dialog = Dialog::Split;
        Ok(())
    }
    pub fn split(&mut self) -> Result<()> {
        let mut c = self.cues().to_vec();
        let i = self.row;
        let q = c.get_mut(i).context("请选择一条字幕")?;
        let t = sec(ms(self.split_at));
        ensure!(
            ms(t) >= ms(q.start) + 50 && ms(t) <= ms(q.end) - 50,
            "断点两边必须各保留至少 50 毫秒"
        );
        let cut = q
            .text
            .char_indices()
            .nth(self.split_pos)
            .context("请选择文字断点")?
            .0;
        let mut next = q.clone();
        next.start = t;
        next.set_source(q.text[cut..].trim().into());
        q.end = t;
        q.set_source(q.text[..cut].trim().into());
        c.insert(i + 1, next);
        self.apply(c)?;
        self.dialog = Dialog::Closed;
        Ok(())
    }
    pub fn propose(&mut self, c: Vec<Cue>) -> Result<()> {
        validate(&c)?;
        if self.cues() == c {
            self.dialog = Dialog::Closed;
            self.info("没有需要修改的字幕");
            return Ok(());
        }
        self.historical = None;
        self.pending = c;
        self.dialog = Dialog::Diff;
        Ok(())
    }
    pub fn compare_history(&mut self, path: &Path) -> Result<()> {
        self.flush()?;
        let d = self.doc.as_ref().context("无工程")?.history_entry(path)?;
        self.pending = d.cues.clone();
        self.historical = Some(d);
        self.dialog = Dialog::Diff;
        Ok(())
    }
    pub fn restore_history(&mut self) -> Result<()> {
        self.flush()?;
        let d = self.historical.as_ref().context("未选择版本")?;
        let current = self.doc.as_ref().context("无工程")?;
        ensure!(current.path == d.path, "当前工程已变更");
        current.snapshot("恢复历史版本前")?;
        d.save()?;
        self.open(d.clone())?;
        self.info("已恢复完整工程，原状态可从历史版本找回");
        Ok(())
    }
    pub fn confirm(&mut self) -> Result<()> {
        self.flush()?;
        self.doc
            .as_ref()
            .context("无工程")?
            .snapshot("应用批量修改前")?;
        let rows = std::mem::take(&mut self.pending);
        self.apply(rows)?;
        self.dialog = Dialog::Closed;
        self.flush()?;
        self.info("修改已保存，可撤销");
        Ok(())
    }
    pub fn busy(&self) -> bool {
        self.active.is_some()
    }
    pub fn service(&mut self, test: Option<&'static str>, assets: Vec<&'static str>) -> Result<()> {
        ensure!(!self.busy() && !self.running, "请等待当前任务结束");
        let cfg = if test.is_some() {
            api::prepared(&self.settings, &self.keys)?
        } else {
            json!({})
        };
        let root = self.root.clone();
        let (tx, rx) = mpsc::channel();
        let stop = stop_flag();
        let usage = Arc::new(Mutex::new(Usage::default()));
        self.active = Some(Active {
            rx,
            stop: stop.clone(),
            usage: usage.clone(),
            since: Instant::now(),
            stage: Instant::now(),
            progress: 0.,
            message: if test.is_some() {
                "正在测试服务".into()
            } else {
                "正在下载本机组件".into()
            },
            batch: None,
            writes: false,
        });
        thread::spawn(move || {
            let run = || -> Result<Outcome> {
                if let Some(kind) = test {
                    return Ok(Outcome::Notice(api::test_service(
                        &cfg, kind, usage, &stop,
                    )?));
                }
                ensure!(!assets.is_empty(), "所选组件已安装");
                for (i, asset) in assets.iter().enumerate() {
                    check(&stop)?;
                    let _ = tx.send(Response::Progress(
                        i as f32 / assets.len() as f32,
                        format!("下载 {asset}  ·  第 {} / {} 项", i + 1, assets.len()),
                    ));
                    crate::assets::install(&root, asset, &stop)?;
                }
                Ok(Outcome::Notice("本机组件下载完成".into()))
            };
            let _ = tx.send(Response::Done(run()));
        });
        Ok(())
    }
    pub fn start(&mut self, action: Action) -> Result<()> {
        ensure!(!self.busy() && !self.running, "请等当前任务结束");
        self.finish_draft()?;
        self.edited();
        self.flush()?;
        self.player.pause();
        let p = self.doc.clone().context("请先打开工程")?;
        self.launch(p, action, None)
    }
    fn launch(&mut self, mut p: Doc, action: Action, batch: Option<usize>) -> Result<()> {
        let (tx, rx) = mpsc::channel();
        let report = tx.clone();
        let mut r = Runner::new(
            &self.root,
            Arc::new(move |n, s| {
                let _ = report.send(Response::Progress(n, s));
            }),
        )?;
        r.engine = self.engine.clone();
        let writes = matches!(action, Action::Generate(..) | Action::Translate(..));
        if batch.is_none() && writes {
            let sender = tx.clone();
            r.preview = Some(Arc::new(move |cues| {
                let _ = sender.send(Response::Partial(cues));
            }));
        }
        self.active = Some(Active {
            rx,
            stop: r.stop.clone(),
            usage: r.usage.clone(),
            since: Instant::now(),
            stage: Instant::now(),
            progress: 0.,
            message: "正在准备".into(),
            batch,
            writes,
        });
        let format = self.batch_format.clone();
        thread::spawn(move || {
            let started = Instant::now();
            let result = (|| -> Result<Outcome> {
                match action {
                    Action::Generate(resume, local) => {
                        r.generate(&mut p, resume, local)?;
                        if batch.is_some() {
                            let dir = p.folder().join("exports");
                            let mode = if flag(&p.options, "bilingual", false) {
                                "bilingual"
                            } else {
                                "original"
                            };
                            let target = dir.join(format!("{}.{}", name(&p.path), format));
                            if format == "mp4" {
                                let info = probe(&r.root, &p.video)?;
                                if info.video {
                                    encode(
                                        &r.root,
                                        &p,
                                        &p.video,
                                        &Export {
                                            clip: false,
                                            target,
                                            start: 0.,
                                            end: info.duration,
                                            mode: mode.into(),
                                            burn: true,
                                            track: track(&p),
                                            sidecar: true,
                                        },
                                        &r.stop,
                                        &|n, s| r.say(n, s),
                                    )?;
                                } else {
                                    formats::export(
                                        &p,
                                        &p.cues,
                                        mode,
                                        &target.with_extension("srt"),
                                    )?;
                                }
                            } else {
                                formats::export(&p, &p.cues, mode, &target)?;
                            }
                        }
                        Ok(Outcome::Reload)
                    }
                    Action::Translate(ids) => {
                        r.translate(&mut p, &ids, false)?;
                        Ok(Outcome::Reload)
                    }
                    Action::Proof(ids) => {
                        r.translate(&mut p, &ids, true)?;
                        Ok(Outcome::Preview(std::mem::take(&mut p.cues)))
                    }
                    Action::Asr(ids, online) => Ok(Outcome::Preview(r.rerun(&p, &ids, online)?)),
                    Action::Speakers(n) => Ok(Outcome::Preview(r.speakers(&p, n)?)),
                    Action::Rebuild => Ok(Outcome::Preview(resegment(&p)?)),
                    Action::Export(e, src) => {
                        let note = encode(&r.root, &p, &src, &e, &r.stop, &|n, s| r.say(n, s))?;
                        Ok(Outcome::Created(e.target.display().to_string(), note))
                    }
                    Action::Prepare => Ok(Outcome::Prepared(cache_copy(&r.root, &p, &r.stop)?)),
                }
            })();
            if writes {
                let _ = api::summarize(
                    &p,
                    started.elapsed(),
                    result.is_ok(),
                    &r.usage.lock().unwrap(),
                );
            }
            let _ = tx.send(Response::Done(result));
        });
        Ok(())
    }
    pub fn enqueue(&mut self, paths: Vec<PathBuf>) {
        if let Err(e) = self.flush() {
            self.fail(e);
            return;
        }
        for path in paths {
            if supported(&path) && path.is_file() {
                self.jobs.push(Batch {
                    media: path,
                    project: None,
                    status: "等待".into(),
                });
            }
        }
        self.player.pause();
        self.page = Page::Queue;
    }
    fn next_job(&mut self) -> Result<()> {
        let Some(i) = self.jobs.iter().position(|b| b.status == "等待") else {
            self.running = false;
            self.refresh();
            return Ok(());
        };
        let j = &mut self.jobs[i];
        let mut opts = self.queue_opts.clone();
        opts["track"] = json!(0);
        let p = if let Some(path) = &j.project {
            Doc::load(path)?
        } else {
            Doc::create(&self.root, &j.media, opts)?
        };
        let resume = p.cache().join("state.json").is_file()
            || matches!(p.status.as_str(), "recognizing" | "aligning");
        j.project = Some(p.path.clone());
        j.status = "处理中".into();
        self.launch(p, Action::Generate(resume, false), Some(i))
    }
    pub fn tick(&mut self, ctx: &eframe::egui::Context) -> Result<()> {
        if !self.preview {
            ctx.request_repaint_after(Duration::from_millis(550));
            if self.inbox_check.elapsed() >= Duration::from_millis(500)
                && !self.busy()
                && self.dialog == Dialog::Closed
            {
                self.inbox_check = Instant::now();
                if let Some(f) = files(&self.root.join("projects/.open"))
                    .into_iter()
                    .find(|p| {
                        ext(p) == "json"
                            && name(p).len() == 12
                            && name(p).bytes().all(|b| b.is_ascii_hexdigit())
                            && !p.is_symlink()
                    })
                {
                    let data = read_json(&f);
                    fs::remove_file(&f)?;
                    let paths: Vec<PathBuf> = serde_json::from_value(data?)?;
                    ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Focus);
                    if paths.len() == 1 {
                        self.import(&paths[0])?;
                    } else if !paths.is_empty() {
                        self.enqueue(paths);
                    }
                }
            }
        }
        if self.active.is_none() && self.engine.resident() {
            ctx.request_repaint_after(Duration::from_secs(10));
        }
        let playing = self.player.playing;
        self.player.tick(ctx);
        if playing && !self.player.playing && self.loop_cue {
            if let Some(c) = self.cues().get(self.row).cloned() {
                self.player.at = c.start;
                self.player.play(c.end)?;
            }
        }
        if self.save_task.as_ref().is_some_and(|t| t.is_finished()) {
            self.wait_save()?;
        }
        if let Some(t) = self.dirty {
            if t.elapsed().as_millis() >= 360 {
                self.save_async()?;
            }
        }
        if self.busy() || self.dirty.is_some() || self.save_task.is_some() || self.running {
            ctx.request_repaint_after(Duration::from_millis(90));
        }
        let mut partial = None;
        if let Some(a) = &mut self.active {
            loop {
                match a.rx.try_recv() {
                    Ok(Response::Partial(rows)) => {
                        partial = Some(rows);
                    }
                    Ok(Response::Progress(n, m)) => {
                        if n < a.progress {
                            a.stage = Instant::now();
                        }
                        a.progress = n;
                        a.message = m;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    outcome => {
                        let result = if let Ok(Response::Done(r)) = outcome {
                            r
                        } else {
                            Err(anyhow::anyhow!("处理线程异常退出"))
                        };
                        let a = self.active.take().unwrap();
                        self.last_usage = a.usage.lock().unwrap().clone();
                        if let Some(i) = a.batch {
                            self.jobs[i].status = match &result {
                                Ok(_) => "已完成".into(),
                                Err(e) => format!("失败  {e}"),
                            };
                            if result.as_ref().is_err_and(|e| e.is::<api::Global>())
                                || a.stop.load(std::sync::atomic::Ordering::Relaxed)
                            {
                                self.running = false;
                            }
                        } else if a.writes {
                            let path = self.doc.as_ref().unwrap().path.clone();
                            self.open(Doc::load(&path)?)?;
                            if result.is_ok() {
                                self.tab = 1;
                            }
                        }
                        match result? {
                            Outcome::Notice(t) => self.info(t),
                            Outcome::Reload => {
                                let estimated = self
                                    .cues()
                                    .iter()
                                    .filter(|c| c.estimated && !c.reviewed)
                                    .count();
                                self.info(if a.batch.is_none() && estimated > 0 {
                                    format!("处理完成，{estimated} 条字幕的时间为估算，请用「质量提示」筛选后核对")
                                } else if self
                                    .doc
                                    .as_ref()
                                    .is_some_and(|p| p.status == "translation_partial")
                                {
                                    "部分译文待重试".into()
                                } else {
                                    "处理完成，工程已保存".into()
                                })
                            }
                            Outcome::Preview(v) => self.propose(v)?,
                            Outcome::Created(path, note) => {
                                self.last_output = Some(path.clone().into());
                                if let Some(note) = note {
                                    self.info(note);
                                    self.info(format!(
                                        "已导出 {path}（显卡编码失败，已改用 CPU，原因见日志）"
                                    ));
                                } else {
                                    self.info(format!("已导出 {path}"));
                                }
                                if self.temporary.is_none() {
                                    self.edited();
                                }
                            }
                            Outcome::Prepared(path) => {
                                self.audio = Some(path);
                                self.waveform();
                                self.info("波形已就绪");
                            }
                        }
                        break;
                    }
                }
            }
        }
        if self.active.is_some() {
            if let (Some(rows), Some(d)) = (partial, &mut self.doc) {
                d.cues = rows;
                self.row = self.row.min(d.cues.len().saturating_sub(1));
                self.refilter();
            }
        }
        if self.active.is_none() && self.running {
            let pending = self.jobs.iter().position(|b| b.status == "等待");
            if let Err(e) = self.next_job() {
                self.running = false;
                if let Some(i) = pending {
                    self.jobs[i].status = format!("失败  {e}");
                }
                return Err(e);
            }
        }
        Ok(())
    }
    pub fn toggle(&mut self) -> Result<()> {
        if self.player.playing {
            self.player.pause();
            self.edited();
            return Ok(());
        }
        let mut end = self.player.info.duration;
        if self.loop_cue {
            if let Some(c) = self.cues().get(self.row).cloned() {
                if self.player.at < c.start || self.player.at >= c.end - 0.01 {
                    self.player.at = c.start;
                }
                end = c.end;
            }
        }
        self.player.play(end)
    }
    pub fn clip(&mut self, selection: bool) -> Result<()> {
        self.flush()?;
        ensure!(self.player.src.is_file(), "请先关联媒体");
        self.player.pause();
        if self.player.info.video && self.player.texture.is_none() {
            self.player.seek(self.player.at);
        }
        self.strip = Some(crate::strip::Strip::new(&self.player));
        self.sidecar = selection;
        self.burn = false;
        self.format = if self.player.info.video { "mp4" } else { "m4a" }.into();
        self.clip = [0., self.player.info.duration];
        if selection {
            self.clip_selection()?;
        }
        self.dialog = Dialog::Clip;
        Ok(())
    }
    pub fn clip_selection(&mut self) -> Result<()> {
        let ids = self.rows();
        ensure!(
            !ids.is_empty() && ids.windows(2).all(|v| v[0] + 1 == v[1]),
            "请先选择连续字幕"
        );
        self.clip = [
            (self.cues()[ids[0]].start - self.pad).max(0.),
            (self.cues()[*ids.last().unwrap()].end + self.pad).min(self.player.info.duration),
        ];
        Ok(())
    }
    pub fn cache_list(&mut self) -> Result<()> {
        let p = self.doc.as_ref().context("请打开工程")?;
        let work = p.folder().join("work");
        self.cache_files.clear();
        for d in std::iter::once(work.clone()).chain(
            files(&work)
                .into_iter()
                .filter(|d| name(d).starts_with("run_")),
        ) {
            if d.is_symlink() {
                continue;
            }
            for sub in [".pipeline", ".preview"] {
                let path = d.join(sub);
                if path.is_symlink() {
                    continue;
                }
                let bytes = files(&path)
                    .iter()
                    .filter_map(|p| p.metadata().ok())
                    .map(|m| m.len())
                    .sum::<u64>();
                if bytes > 0 {
                    self.cache_files.push((path, bytes));
                }
            }
        }
        self.cache_index = 0;
        self.dialog = Dialog::Cache;
        Ok(())
    }
    pub fn archive_cache(&mut self) -> Result<()> {
        let p = self.doc.as_ref().unwrap();
        let (dir, _) = self
            .cache_files
            .get(self.cache_index)
            .context("请选择缓存")?;
        ensure!(dir != &p.cache(), "当前识别缓存仍在使用");
        ensure!(
            dir.canonicalize()?.starts_with(p.folder().canonicalize()?) && !dir.is_symlink(),
            "缓存位置异常"
        );
        if let Some(w) = &self.audio {
            if w.starts_with(dir) {
                self.audio = None;
                self.wave.clear();
            }
        }
        let bin = self.root.join("projects/.trash-cache");
        fs::create_dir_all(&bin)?;
        let tgt = bin.join(id());
        fs::rename(dir, &tgt)?;
        write_json(&tgt.join("restore.json"), &json!({"original":dir}))?;
        self.info("已移至 projects/.trash-cache，保留恢复路径");
        self.cache_list()
    }
}
