use crate::subtitles;
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    fs,
    path::Path,
    sync::{atomic::Ordering, Arc, Mutex},
    thread::{self, JoinHandle},
    time::Instant,
};
use yingzi::{
    api,
    doc::{self, flag, text, Cue, Doc},
    inference, mcp_write_lock,
    media::{self, Stop},
    pipeline::{self, Progress, Runner},
};

struct Active {
    info: Value,
    started: Instant,
    progress: Arc<Mutex<(f32, String)>>,
    stop: Stop,
    worker: JoinHandle<Result<Value>>,
}

impl Active {
    fn status(&self) -> Value {
        let mut value = self.info.clone();
        let progress = self.progress.lock().unwrap();
        value["progress"] = json!(progress.0);
        value["message"] = json!(progress.1);
        value["elapsed_seconds"] = json!(self.started.elapsed().as_secs());
        value["state"] = json!(if self.stop.load(Ordering::Relaxed) {
            "cancelling"
        } else {
            "running"
        });
        value
    }
}

#[derive(Default)]
pub struct Jobs {
    active: Option<Active>,
    finished: VecDeque<Value>,
}

impl Drop for Jobs {
    fn drop(&mut self) {
        // EOF or a broken output pipe: let the pipeline checkpoint and reap its children.
        if let Some(job) = self.active.take() {
            job.stop.store(true, Ordering::Relaxed);
            let _ = job.worker.join();
        }
    }
}

impl Jobs {
    fn reap(&mut self) {
        if !self.active.as_ref().is_some_and(|j| j.worker.is_finished()) {
            return;
        }
        let job = self.active.take().unwrap();
        let mut value = job.status();
        let (state, message) = match job.worker.join() {
            Ok(Ok(result)) => {
                let partial = result["project_status"] == "translation_partial";
                value["result"] = result;
                value["progress"] = json!(1.0);
                if partial {
                    ("partial", "部分译文尚未完成，可继续翻译".to_string())
                } else {
                    ("succeeded", "已完成".to_string())
                }
            }
            Ok(Err(_)) if job.stop.load(Ordering::Relaxed) => {
                ("cancelled", "已取消，已写入的断点保留".to_string())
            }
            Ok(Err(e)) => ("failed", format!("{e:#}")),
            Err(_) => ("failed", "后台处理线程异常退出".to_string()),
        };
        value["state"] = json!(state);
        value["message"] = json!(message);
        self.finished.push_front(value);
        self.finished.truncate(32);
    }

    pub fn latest(&mut self) -> Option<Value> {
        self.status(None).ok()
    }

    pub fn status(&mut self, id: Option<&str>) -> Result<Value> {
        self.reap();
        let matches = |v: &Value| id.is_none_or(|id| v["job_id"] == id);
        if let Some(job) = self.active.as_ref().filter(|j| matches(&j.info)) {
            return Ok(job.status());
        }
        self.finished
            .iter()
            .find(|v| matches(v))
            .cloned()
            .context("本会话中找不到该任务。重连后请用 yingzi_list_projects 查看工程")
    }

    pub fn cancel(&mut self, id: &str) -> Result<Value> {
        self.reap();
        if let Some(job) = self.active.as_ref().filter(|j| j.info["job_id"] == id) {
            job.stop.store(true, Ordering::Relaxed);
        }
        self.status(Some(id))
    }

    pub fn start(&mut self, root: &Path, name: &str, args: &Value) -> Result<Value> {
        self.reap();
        if let Some(job) = &self.active {
            bail!("已有后台任务运行中，job_id={}", job.info["job_id"]);
        }
        let progress = Arc::new(Mutex::new((0.0, String::from("正在准备"))));
        let sink = progress.clone();
        let report: Progress = Arc::new(move |n, message| {
            *sink.lock().unwrap() = (n.clamp(0., 1.), message);
        });
        let id = doc::id();
        let task = thread::Builder::new().name(format!("yingzi-{id}"));
        let mut info = json!({"kind":name,"job_id":id});
        let stop = media::stop_flag();
        let worker = if name == "yingzi_export_media" {
            let p = subtitles::project(root, args)?;
            info["project_path"] = json!(p.path);
            info["device"] = if args["format"] == "mp4" {
                args["device"].clone()
            } else {
                json!("cpu")
            };
            let root = root.to_path_buf();
            let args = args.clone();
            let stop = stop.clone();
            task.spawn(move || render(&root, p, &args, &stop, report))?
        } else {
            let lock = mcp_write_lock(root)?;
            let mut runner = Runner::new(root, report)?;
            runner.stop = stop.clone();
            let resume = name == "yingzi_resume";
            let mut p = if resume {
                resume_project(root, args)?
            } else {
                new_project(&runner, args)?
            };
            info["project_path"] = json!(p.path);
            info["device"] = args["device"].clone();
            task.spawn(move || {
                let _lock = lock;
                media::check(&runner.stop)?;
                if resume && !p.cues.is_empty() {
                    runner.translate(&mut p, &[], false)?;
                } else {
                    runner.generate(&mut p, resume, false)?;
                }
                let mut result = json!({
                    "project_status":p.status,"cue_count":p.cues.len(),
                    "estimated_count":p.cues.iter().filter(|c| c.estimated).count()
                });
                for file in [
                    "original.srt",
                    "translated.srt",
                    "bilingual.srt",
                    "bilingual.vtt",
                ] {
                    let path = p.work().join(file);
                    if path.is_file() {
                        result["files"][file] = json!(path);
                    }
                }
                Ok(result)
            })?
        };
        self.active = Some(Active {
            info,
            started: Instant::now(),
            progress,
            stop,
            worker,
        });
        self.status(Some(&id))
    }
}

fn new_project(runner: &Runner, args: &Value) -> Result<Doc> {
    let root = &runner.root;
    let path = subtitles::media_path(args)?;
    let language = match text(args, "language") {
        "zh" => "Chinese",
        "ja" => "Japanese",
        "en" => "English",
        _ => "",
    };
    let bilingual = flag(args, "bilingual", false) && language != "Chinese";
    inference::ensure_ready(root)?;
    for key in ["asr_model", "align_model"] {
        ensure!(
            api::model_path(root, &runner.config, key)
                .join("config.json")
                .is_file(),
            "请先在映字的模型管理中安装 {key}"
        );
    }
    if bilingual {
        api::check_local(root, &runner.config)?;
    }
    let track = args["track"].as_u64().unwrap() as usize;
    ensure!(
        track < media::probe(root, &path)?.tracks,
        "音轨不存在，请先用 yingzi_probe 查看音轨"
    );
    // Never inherit online service preferences from the desktop's settings.json.
    Doc::create(
        root,
        &path,
        json!({
            "device":args["device"],"language":language,"track":track,"context":args["context"],
            "recognition_backend":"local","translation_backend":"local","bilingual":bilingual,
            "export_mode":if bilingual {"bilingual"} else {"original"},
            "segmentation_mode":if args["max_chars"].is_number() {"fixed"} else {"smart"},
            "max_chars":args["max_chars"].as_u64().unwrap_or(30)
        }),
    )
}

fn resume_project(root: &Path, args: &Value) -> Result<Doc> {
    let mut p = subtitles::project(root, args)?;
    ensure!(
        p.options["recognition_backend"] != "online"
            && (!flag(&p.options, "bilingual", false)
                || p.options["translation_backend"] != "online"),
        "MCP 只支持本机任务，不能继续在线工程"
    );
    if p.cues.is_empty() {
        ensure!(
            matches!(p.status.as_str(), "draft" | "recognizing" | "aligning")
                && p.cache().join("state.json").is_file(),
            "无可继续的识别断点。如需创建新工程，请用 yingzi_transcribe"
        );
        subtitles::local_path(&p.video)?;
        // Runner::generate checks the full media, track, language, prompt and model fingerprint.
    } else {
        ensure!(
            matches!(
                p.status.as_str(),
                "translating" | "translation_partial" | "complete"
            ) && flag(&p.options, "bilingual", false)
                && p.cues.iter().any(Cue::pending),
            "工程已有字幕且没有可继续的本机翻译，已保留现有内容"
        );
    }
    let folder = p.folder().canonicalize()?;
    for dir in [p.work(), p.cache()] {
        if dir.try_exists()? {
            ensure!(dir.canonicalize()?.starts_with(&folder), "工程缓存路径越界");
        }
    }
    p.options["device"] = args["device"].clone();
    Ok(p)
}

fn render(root: &Path, p: Doc, args: &Value, stop: &Stop, report: Progress) -> Result<Value> {
    media::check(stop)?;
    subtitles::local_path(&p.video)?;
    ensure!(
        p.video.is_file() && media::supported(&p.video),
        "请先重新关联原媒体"
    );
    let format = text(args, "format");
    let burn = flag(args, "burn", format == "mp4");
    ensure!(!burn || format == "mp4", "只有 MP4 可以烧录字幕");
    let start = doc::sec(args["start_ms"].as_i64().unwrap_or(0));
    let end = doc::sec(args["end_ms"].as_i64().unwrap_or(3_600_000_000));
    ensure!(start < end, "结束时间须晚于开始时间");
    let dir = root.join("output/mcp");
    fs::create_dir_all(&dir)?;
    let work = tempfile::Builder::new()
        .prefix("export-")
        .tempdir_in(&dir)?;
    let target = work
        .path()
        .join(format!("{}.{format}", doc::safe(&doc::name(&p.path))));
    let export = media::Export {
        target: target.clone(),
        start,
        end,
        mode: text(args, "mode").into(),
        burn,
        sidecar: flag(args, "sidecar", false),
        clip: format != "mp4" || start > 0.0 || args["end_ms"].is_number(),
        track: pipeline::track(&p),
    };
    let prefer_gpu = format == "mp4" && args["device"] == "auto";
    let note =
        media::encode_with_gpu_preference(root, &p, &p.video, &export, prefer_gpu, stop, &*report)?;
    let _ = work.keep();
    Ok(json!({
        "output_path":target,"sidecar":export.sidecar.then(||target.with_extension("srt")),
        "encoder":if prefer_gpu && note.is_none() {"nvenc"} else {"cpu"},
        "note":note
    }))
}
