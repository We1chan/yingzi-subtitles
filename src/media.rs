use crate::{doc::*, formats, timeline::clipped};
use anyhow::{bail, ensure, Context, Result};
use eframe::egui;
use std::{
    fs,
    io::{BufRead, BufReader, Cursor, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};
pub type Stop = Arc<AtomicBool>;
pub fn stop_flag() -> Stop {
    Arc::new(AtomicBool::new(false))
}
pub fn check(s: &Stop) -> Result<()> {
    ensure!(!s.load(Ordering::Relaxed), "已取消，已完成的进度已保存");
    Ok(())
}
pub fn cmd(path: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x08000000);
    }
    c
}
pub fn ff(root: &Path) -> Command {
    let mut exe = root.join("runtime-native/ffmpeg.exe");
    if !exe.is_file() {
        exe = crate::root()
            .ok()
            .map(|p| p.join("runtime-native/ffmpeg.exe"))
            .filter(|p| p.is_file())
            .unwrap_or_else(|| "ffmpeg.exe".into());
    }
    let mut c = cmd(exe);
    c.args(["-nostdin", "-hide_banner"]);
    c
}
pub fn audio_only(p: &Path) -> bool {
    matches!(
        ext(p).as_str(),
        "mp3" | "wav" | "flac" | "m4a" | "ogg" | "opus" | "aac" | "wma" | "aif" | "aiff" | "mka"
    )
}
pub fn supported(p: &Path) -> bool {
    audio_only(p)
        || matches!(
            ext(p).as_str(),
            "mp4"
                | "mov"
                | "m4v"
                | "mkv"
                | "avi"
                | "webm"
                | "ts"
                | "flv"
                | "mpg"
                | "wmv"
                | "mpeg"
                | "mts"
                | "m2ts"
                | "ogv"
                | "3gp"
                | "3g2"
        )
}
#[derive(Default, Debug, Clone)]
pub struct Info {
    pub duration: f64,
    pub video: bool,
    pub tracks: usize,
    pub kbps: u32,
    pub video_kbps: Option<u32>,
    pub audio: Vec<(String, Option<u32>)>,
}
#[derive(Debug)]
pub struct VideoPlan {
    pub tracks: Vec<(usize, bool)>,
    pub kbps: Option<u32>,
    pub audio_kbps: Option<u32>,
}
impl Info {
    pub fn plan(&self, opts: &serde_json::Value, track: usize) -> Result<VideoPlan> {
        let mode = text(opts, "audio_mode");
        let all = opts["audio_track"] == "all"
            || opts["audio_track"].is_null() && flag(opts, "all_audio", true);
        let index = number(opts, "audio_track", number(opts, "track", track as f64)) as usize;
        let mut tracks = vec![];
        let mut audio_kbps = Some(0u32);
        if mode != "none" && !self.audio.is_empty() {
            ensure!(
                all || index < self.audio.len(),
                "所选音轨不存在，请重新选择"
            );
            for (i, (codec, rate)) in self
                .audio
                .iter()
                .enumerate()
                .filter(|(i, _)| all || *i == index)
            {
                let compatible = matches!(codec.as_str(), "aac" | "mp3" | "ac3" | "eac3" | "alac");
                ensure!(
                    mode != "copy" || compatible,
                    "第 {} 音轨无法直接复制，请选择自动或 AAC",
                    i + 1
                );
                let copy = mode != "aac" && compatible;
                let rate = if copy {
                    *rate
                } else {
                    Some(number(opts, "audio_bitrate", 128.).clamp(64., 320.) as u32)
                };
                audio_kbps = audio_kbps.zip(rate).map(|(a, b)| a.saturating_add(b));
                tracks.push((i, copy));
            }
        }
        let kbps = match text(opts, "rate_mode") {
            "bitrate" => Some(number(opts, "video_bitrate", 4000.).clamp(1., 200000.) as u32),
            "source" => {
                let mut rate = self.video_kbps.unwrap_or_else(|| {
                    self.kbps
                        .saturating_sub(self.audio.iter().map(|(_, b)| b.unwrap_or(128)).sum())
                });
                if let Some(audio) = audio_kbps {
                    rate =
                        rate.min(((self.kbps as f64 * 0.98).round() as u32).saturating_sub(audio));
                }
                ensure!(
                    rate > 0,
                    "源文件码率不足以容纳所选音轨，请降低音频码率或选择恒定画质"
                );
                Some(rate)
            }
            _ => None,
        };
        Ok(VideoPlan {
            tracks,
            kbps,
            audio_kbps,
        })
    }
}
impl VideoPlan {
    pub fn estimate(&self, seconds: f64) -> Option<f64> {
        Some((self.kbps? as f64 + self.audio_kbps? as f64) * seconds * 1.02 / 8000.)
    }
}
pub fn probe(root: &Path, path: &Path) -> Result<Info> {
    let r = ff(root)
        .arg("-i")
        .arg(path)
        .output()
        .context("无法启动 FFmpeg")?;
    let s = String::from_utf8_lossy(&r.stderr);
    let duration = parse_time(
        s.split("Duration: ")
            .nth(1)
            .and_then(|v| v.split(',').next())
            .context("无法读取媒体时长")?,
    )?;
    let bitrate = |line: &str| -> Option<u32> {
        let (left, _) = line.split_once(" kb/s")?;
        Some(left.split_whitespace().last()?.parse::<f64>().ok()?.round() as u32)
    };
    let audio = s
        .lines()
        .filter(|l| l.contains("Stream #"))
        .filter_map(|l| {
            let codec = l
                .split_once("Audio:")?
                .1
                .split_whitespace()
                .next()?
                .trim_end_matches(',');
            Some((codec.to_string(), bitrate(l)))
        })
        .collect::<Vec<_>>();
    let tracks = audio.len();
    let video_kbps = s
        .lines()
        .find(|l| l.contains("Stream #") && l.contains("Video:") && !l.contains("attached pic"))
        .and_then(bitrate);
    let video = !audio_only(path)
        && s.lines()
            .any(|l| l.contains("Stream #") && l.contains("Video:") && !l.contains("attached pic"));
    ensure!(duration > 0. && (tracks > 0 || video), "没有可播放的轨道");
    Ok(Info {
        duration,
        video,
        tracks,
        audio,
        video_kbps,
        kbps: (fs::metadata(path)?.len() as f64 * 0.008 / duration) as u32,
    })
}
pub struct Process(pub Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
pub fn execute(c: &mut Command, stop: &Stop) -> Result<()> {
    execute_with(c.stdout(Stdio::null()), stop, &|_| {})
}
/// With a piped stdout, `report` receives the encoded seconds printed by
/// FFmpeg's `-progress pipe:1`.
fn execute_with(c: &mut Command, stop: &Stop, report: &dyn Fn(f64)) -> Result<()> {
    check(stop)?;
    let log = tempfile::tempfile()?;
    let mut p = Process(
        c.stderr(log.try_clone()?)
            .spawn()
            .context("无法启动 FFmpeg")?,
    );
    let position = Arc::new(AtomicU64::new(0));
    if let Some(out) = p.0.stdout.take() {
        let position = position.clone();
        thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Some(t) = line
                    .strip_prefix("out_time_us=")
                    .and_then(|t| t.trim().parse().ok())
                {
                    position.store(t, Ordering::Relaxed);
                }
            }
        });
    }
    let mut last = 0;
    loop {
        check(stop)?;
        let now = position.load(Ordering::Relaxed);
        if now != last {
            last = now;
            report(now as f64 / 1e6);
        }
        if let Some(status) = p.0.try_wait()? {
            if !status.success() {
                use std::io::Seek;
                let mut f = log;
                f.rewind()?;
                let mut b = Vec::new();
                f.read_to_end(&mut b)?;
                bail!(
                    "FFmpeg 处理失败  {}",
                    String::from_utf8_lossy(&b[b.len().saturating_sub(600)..])
                );
            }
            return Ok(());
        }
        thread::sleep(Duration::from_millis(45));
    }
}
pub fn extract(
    root: &Path,
    input: &Path,
    track: usize,
    path: &Path,
    stop: &Stop,
) -> Result<(f64, u64)> {
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent)?;
    let tmp = tempfile::Builder::new()
        .suffix(".wav")
        .tempfile_in(parent)?;
    execute(
        ff(root)
            .args(["-v", "error", "-y", "-i"])
            .arg(input)
            .args([
                "-map",
                &format!("0:a:{track}"),
                "-vn",
                "-af",
                "aresample=16000:async=1:first_pts=0",
                "-ac",
                "1",
                "-ar",
                "16000",
                "-c:a",
                "pcm_s16le",
            ])
            .arg(tmp.path()),
        stop,
    )?;
    let dur = wav_duration(tmp.path())?;
    let size = tmp.as_file().metadata()?.len();
    tmp.persist(path)?;
    Ok((dur, size))
}
pub fn wav_duration(p: &Path) -> Result<f64> {
    let f = hound::WavReader::open(p)?;
    let spec = f.spec();
    ensure!(
        spec.sample_rate == 16000
            && spec.bits_per_sample == 16
            && spec.channels == 1
            && f.duration() > 0,
        "需要单声道 16 kHz PCM 缓存"
    );
    Ok(f.duration() as f64 / 16000.)
}
pub fn pcm(p: &Path, start: f64, end: f64) -> Result<Vec<i16>> {
    let mut f = hound::WavReader::open(p)?;
    ensure!(
        f.spec().channels == 1 && f.spec().sample_rate == 16000 && start >= 0. && end > start,
        "音频范围无效"
    );
    let a = (start * 16000.).round() as u32;
    let b = ((end * 16000.).round() as u32).min(f.duration());
    ensure!(a < b, "所选片段超出音频范围");
    f.seek(a)?;
    Ok(f.samples::<i16>()
        .take((b - a) as usize)
        .collect::<Result<_, _>>()?)
}
pub fn wav_bytes(p: &Path, start: f64, end: f64) -> Result<Vec<u8>> {
    let samples = pcm(p, start, end)?;
    let mut out = Cursor::new(vec![]);
    let mut w = hound::WavWriter::new(
        &mut out,
        hound::WavSpec {
            channels: 1,
            bits_per_sample: 16,
            sample_rate: 16000,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    let mut writer = w.get_i16_writer(samples.len() as u32);
    for s in samples {
        writer.write_sample(s);
    }
    writer.flush()?;
    w.finalize()?;
    Ok(out.into_inner())
}
pub fn peaks(p: &Path, start: f64, end: f64, bins: usize) -> Result<Vec<f32>> {
    let data = pcm(p, start, end)?;
    let mut v = vec![0u16; bins.max(1)];
    let n = v.len();
    for (i, s) in data.iter().enumerate() {
        let j = i * n / data.len();
        v[j] = v[j].max(s.unsigned_abs());
    }
    let max = (*v.iter().max().unwrap()).max(320) as f32;
    Ok(v.iter().map(|k| *k as f32 / max).collect())
}

pub struct Export {
    pub target: PathBuf,
    pub start: f64,
    pub end: f64,
    pub mode: String,
    pub burn: bool,
    pub sidecar: bool,
    pub clip: bool,
    pub track: usize,
}
/// Returns a note when the result was produced in another way than requested.
pub fn encode(
    root: &Path,
    doc: &Doc,
    src: &Path,
    e: &Export,
    stop: &Stop,
    report: &dyn Fn(f32, String),
) -> Result<Option<String>> {
    // Desktop quick trims retain their CPU preset. MCP selects the device per request.
    let prefer_gpu = !e.clip && text(&doc.options["video_export"], "encoder") != "cpu";
    encode_with_gpu_preference(root, doc, src, e, prefer_gpu, stop, report)
}

pub fn encode_with_gpu_preference(
    root: &Path,
    doc: &Doc,
    src: &Path,
    e: &Export,
    prefer_gpu: bool,
    stop: &Stop,
    report: &dyn Fn(f32, String),
) -> Result<Option<String>> {
    let target = &e.target;
    let suffix = ext(target);
    let video = suffix == "mp4";
    ensure!(
        matches!(suffix.as_str(), "m4a" | "wav" | "mp3" | "mp4" | "flac"),
        "不支持的格式"
    );
    ensure!(
        src != target
            && target != &doc.video
            && (!target.exists() || src.canonicalize()? != target.canonicalize()?),
        "不能覆盖原媒体"
    );
    let info = probe(root, src)?;
    let end = e.end.min(info.duration);
    ensure!(
        e.start >= 0. && end > e.start && (!video || info.video),
        "片段范围或视频格式无效"
    );
    let clipped = clipped(&doc.cues, e.start, end);
    let side = target.with_extension("srt");
    let side_data = if e.sidecar {
        ensure!(!side.exists(), "同名 SRT 已存在，请更换导出名称");
        Some(formats::render(&clipped, &e.mode, "srt", &doc.options)?)
    } else {
        None
    };
    let dir = target.parent().context("请选择有效的输出文件夹")?;
    fs::create_dir_all(dir)?;
    let work = tempfile::tempdir_in(dir)?;
    // Accurate cuts require re-encoding the chosen audio track even for AAC.
    let slice = serde_json::json!({"audio_track":e.track,"audio_mode":"aac","audio_bitrate":192,"rate_mode":"quality","preset":"fast","crf":18});
    let opts = if e.clip {
        &slice
    } else {
        &doc.options["video_export"]
    };
    let plan = video.then(|| info.plan(opts, e.track)).transpose()?;
    let cropped =
        e.burn && flag(opts, "crop_subtitles", false) && formats::can_crop(&clipped, &doc.options);
    if e.burn {
        ensure!(video, "只有 MP4 可以烧录字幕");
        let ass = formats::burn_script(&clipped, &e.mode, &doc.options, cropped)?;
        fs::write(work.path().join("caption.ass"), ass)?;
    }
    let temp = work.path().join(format!("output.{suffix}"));
    let encode_once = |gpu: bool, label: &str| -> Result<()> {
        report(0., label.into());
        let mut c = ff(root);
        c.current_dir(work.path())
            .stdout(Stdio::piped())
            .args([
                "-y",
                "-v",
                "error",
                "-nostats",
                "-progress",
                "pipe:1",
                "-abort_on",
                "empty_output_stream",
                "-ss",
                &format!("{:.3}", e.start),
                "-i",
            ])
            .arg(src)
            .args([
                "-t",
                &format!("{:.3}", end - e.start),
                "-map_chapters",
                "-1",
            ]);
        if video {
            let mut filter = "pad=ceil(iw/2)*2:ceil(ih/2)*2".to_owned();
            match text(opts,"resolution"){
                "1080"=>filter+=",scale=w='min(iw,1920)':h='min(ih,1080)':force_original_aspect_ratio=decrease:force_divisible_by=2",
                "720"=>filter+=",scale=w='min(iw,1280)':h='min(ih,720)':force_original_aspect_ratio=decrease:force_divisible_by=2",_=>{}
            }
            if cropped {
                // Render only the lower strip. Both branches keep the same frame timestamps.
                filter+=",split[base][lower];[lower]crop=iw:ceil(ih/4)*2:0:ih-oh,ass=caption.ass[layer];[base][layer]overlay=0:main_h-overlay_h";
            } else if e.burn {
                filter += ",ass=caption.ass";
            }
            let codec = match (gpu, text(opts, "codec") == "hevc") {
                (true, true) => "hevc_nvenc",
                (true, false) => "h264_nvenc",
                (false, true) => "libx265",
                _ => "libx264",
            };
            c.args([
                "-map",
                "0:V:0",
                "-vf",
                &filter,
                "-pix_fmt",
                "yuv420p",
                "-c:v",
                codec,
                "-preset",
                match (gpu, text(opts, "preset")) {
                    (true, "ultrafast") => "p1",
                    (true, "fast") => "p3",
                    (true, "slow") => "p6",
                    (true, _) => "p4",
                    (false, "ultrafast") => "ultrafast",
                    (false, "slow") => "slow",
                    (false, "fast") => "fast",
                    _ => "medium",
                },
            ]);
            let plan = plan.as_ref().unwrap();
            if let Some(rate) = plan.kbps {
                c.args(["-b:v", &format!("{rate}k")]);
            } else {
                c.args([
                    if gpu { "-cq" } else { "-crf" },
                    &format!("{}", number(opts, "crf", 23.).clamp(10., 40.)),
                ]);
            }
            for (out, (i, copy)) in plan.tracks.iter().enumerate() {
                c.args([
                    "-map",
                    &format!("0:a:{i}"),
                    &format!("-c:a:{out}"),
                    if *copy { "copy" } else { "aac" },
                ]);
                if !copy {
                    if e.clip {
                        c.args([
                            &format!("-filter:a:{out}"),
                            "aresample=async=1:first_pts=0,apad",
                        ]);
                    }
                    c.args([
                        &format!("-b:a:{out}"),
                        &format!(
                            "{}k",
                            number(opts, "audio_bitrate", 128.).clamp(64., 320.) as u32
                        ),
                    ]);
                    let rate = number(opts, "sample_rate", 0.) as u32;
                    let channels = number(opts, "channels", 0.) as u32;
                    if matches!(rate, 44100 | 48000) {
                        c.args([format!("-ar:a:{out}"), rate.to_string()]);
                    }
                    if matches!(channels, 1 | 2) {
                        c.args([format!("-ac:a:{out}"), channels.to_string()]);
                    }
                }
            }
            if plan.tracks.is_empty() {
                c.arg("-an");
            }
        } else {
            c.args([
                "-map",
                &format!("0:a:{}", e.track),
                "-af",
                "aresample=async=1:first_pts=0,apad",
            ]);
            match suffix.as_str() {
                "mp3" => c.args(["-c:a", "libmp3lame", "-q:a", "2"]),
                "wav" => c.args(["-c:a", "pcm_s16le"]),
                "flac" => c.args(["-c:a", "flac"]),
                _ => c.args([
                    "-c:a",
                    "aac",
                    "-b:a",
                    &format!("{}k", number(opts, "audio_bitrate", 192.).clamp(64., 320.)),
                ]),
            };
        }
        if video || suffix == "m4a" {
            c.args(["-movflags", "+faststart"]);
        }
        execute_with(c.arg(&temp), stop, &|t| {
            let n = (t / (end - e.start)).clamp(0., 0.99);
            report(n as f32, format!("{label}  {:.0}%", n * 100.));
        })
    };
    let mut note = None;
    if video && prefer_gpu {
        if let Err(err) = encode_once(true, "正在用显卡编码") {
            check(stop)?;
            // The CPU encoder writes to the same disk and cannot help here.
            if err.to_string().contains("No space left") {
                return Err(err);
            }
            encode_once(false, "显卡编码不可用，正在用 CPU 编码")?;
            note = Some(format!("显卡编码失败，已改用 CPU。{err}"));
        }
    } else {
        encode_once(
            false,
            if video {
                "正在编码视频"
            } else {
                "正在编码音频"
            },
        )?;
    }
    ensure!(temp.metadata()?.len() > 0, "输出文件为空");
    check(stop)?;
    if let Some(s) = side_data {
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        use std::io::Write;
        tmp.write_all(s.as_bytes())?;
        tmp.persist_noclobber(&side)?;
    }
    fs::rename(temp, target)?;
    Ok(note)
}

const W: usize = 768;
const H: usize = 432;
// The lightweight egui overlay is immediate during playback/dragging. Render
// a paused caption once with the same font selection and ASS layout as export.
#[derive(Default)]
pub struct CaptionPreview {
    key: String,
    changed: Option<Instant>,
    pending: Option<mpsc::Receiver<(String, Option<egui::ColorImage>)>>,
    image: Option<egui::TextureHandle>,
}
impl CaptionPreview {
    pub fn draw(
        &mut self,
        root: &Path,
        ctx: &egui::Context,
        script: String,
    ) -> Option<egui::TextureId> {
        if script != self.key {
            self.key = script;
            self.changed = Some(Instant::now());
            self.image = None;
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok((key, frame)) => {
                    if key == self.key {
                        self.image = frame.map(|image| {
                            ctx.load_texture("caption", image, egui::TextureOptions::LINEAR)
                        });
                    }
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.pending = None,
                Err(mpsc::TryRecvError::Empty) => return None,
            }
        }
        if let Some(since) = self.changed {
            if since.elapsed() < Duration::from_millis(150) {
                ctx.request_repaint_after(Duration::from_millis(160));
                return None;
            }
            self.changed = None;
            let (tx, rx) = mpsc::channel();
            self.pending = Some(rx);
            let root = root.to_owned();
            let code = self.key.clone();
            let ctx = ctx.clone();
            thread::spawn(move || {
                let img = caption_frame(&root, &code).ok();
                let _ = tx.send((code, img));
                ctx.request_repaint();
            });
        }
        self.image.as_ref().map(|t| t.id())
    }
}
pub fn caption_frame(root: &Path, script: &str) -> Result<egui::ColorImage> {
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("caption.ass"), script)?;
    let output = ff(root)
        .current_dir(dir.path())
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black@0:s=1280x720:r=1,format=rgba",
            "-vf",
            "ass=caption.ass:alpha=1",
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-",
        ])
        .output()?;
    ensure!(
        output.status.success() && output.stdout.len() == 1280 * 720 * 4,
        "字幕预览渲染失败"
    );
    Ok(egui::ColorImage::from_rgba_premultiplied(
        [1280, 720],
        &output.stdout,
    ))
}

const PCM_RATE: u32 = 48000;
#[derive(Default)]
struct Clock {
    samples: AtomicU64,
    ended: AtomicBool,
}
/// Decoded stereo PCM. Counts the samples taken by the audio device, so the
/// playhead follows what is heard instead of when FFmpeg was started.
struct PcmStream {
    chunks: mpsc::Receiver<Vec<i16>>,
    chunk: std::vec::IntoIter<i16>,
    silent: bool,
    rate: u32,
    clock: Arc<Clock>,
}
impl Iterator for PcmStream {
    type Item = i16;
    fn next(&mut self) -> Option<i16> {
        if std::mem::take(&mut self.silent) {
            return Some(0);
        }
        loop {
            if let Some(s) = self.chunk.next() {
                self.clock.samples.fetch_add(1, Ordering::Relaxed);
                return Some(s);
            }
            match self.chunks.try_recv() {
                Ok(chunk) => self.chunk = chunk.into_iter(),
                // Fill a gap with whole silent frames to keep both channels in order.
                Err(mpsc::TryRecvError::Empty) => {
                    self.silent = true;
                    return Some(0);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.clock.ended.store(true, Ordering::Relaxed);
                    return None;
                }
            }
        }
    }
}
impl rodio::Source for PcmStream {
    fn current_frame_len(&self) -> Option<usize> {
        Some(32768)
    }
    fn channels(&self) -> u16 {
        2
    }
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

pub struct Player {
    pub at: f64,
    pub speed: f32,
    pub volume: f32,
    pub playing: bool,
    pub until: f64,
    pub info: Info,
    pub src: PathBuf,
    pub root: PathBuf,
    pub track: usize,
    pub texture: Option<egui::TextureHandle>,
    pub caption: CaptionPreview,
    frames: Option<mpsc::Receiver<(f64, Vec<u8>)>>,
    future: Option<(f64, Vec<u8>)>,
    stop: Stop,
    base: f64,
    since: Instant,
    clock: Option<Arc<Clock>>,
    sink: Option<rodio::Sink>,
    device: Option<(rodio::OutputStream, rodio::OutputStreamHandle)>,
}
impl Player {
    pub fn new(root: &Path) -> Self {
        Self {
            at: 0.,
            speed: 1.,
            volume: 0.7,
            playing: false,
            until: 0.,
            info: Info::default(),
            src: PathBuf::new(),
            root: root.into(),
            track: 0,
            texture: None,
            caption: CaptionPreview::default(),
            frames: None,
            future: None,
            stop: stop_flag(),
            base: 0.,
            since: Instant::now(),
            clock: None,
            sink: None,
            device: None,
        }
    }
    pub fn open(&mut self, src: &Path, track: usize) -> Result<()> {
        self.pause();
        self.src = src.into();
        self.texture = None;
        self.info = Info::default();
        self.at = 0.;
        self.info = probe(&self.root, src)?;
        self.track = track.min(self.info.tracks.saturating_sub(1));
        self.until = self.info.duration;
        Ok(())
    }
    pub fn pause(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.playing = false;
        self.frames = None;
        self.future = None;
        self.clock = None;
        if let Some(s) = self.sink.take() {
            s.stop();
        }
    }
    pub fn seek(&mut self, t: f64) {
        self.pause();
        self.at = t.clamp(0., self.info.duration);
        self.video(false);
    }
    fn video(&mut self, motion: bool) {
        if !self.info.video {
            return;
        }
        let (tx, rx) = mpsc::sync_channel(4);
        self.frames = Some(rx);
        let mut c = ff(&self.root);
        let start = self.at;
        let path = self.src.clone();
        thread::spawn(move || {
            c.args(["-v","error","-ss",&start.to_string(),"-i"]).arg(path)
                .args(["-map","0:V:0","-an","-vf","fps=24,scale=768:432:force_original_aspect_ratio=decrease,pad=768:432:(ow-iw)/2:(oh-ih)/2,setsar=1","-pix_fmt","rgb24","-f","rawvideo","pipe:1"]);
            let Ok(p) = c.stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else {
                return;
            };
            let mut p = Process(p);
            let mut pipe = p.0.stdout.take().unwrap();
            for i in 0.. {
                let mut data = vec![0; W * H * 3];
                if pipe.read_exact(&mut data).is_err()
                    || tx.send((start + i as f64 / 24., data)).is_err()
                    || !motion
                {
                    break;
                }
            }
        });
    }
    pub fn play(&mut self, end: f64) -> Result<()> {
        self.pause();
        ensure!(self.info.duration > 0., "没有可用的媒体或缓存音频");
        if self.at >= end {
            self.at = 0.;
        }
        self.until = end.min(self.info.duration);
        self.stop = stop_flag();
        let stop = self.stop.clone();
        let at = self.at;
        if self.info.tracks > 0 {
            if self.device.is_none() {
                self.device =
                    Some(rodio::OutputStream::try_default().context("无法打开音频输出设备")?);
            }
            let sink = rodio::Sink::try_new(&self.device.as_ref().unwrap().1)?;
            sink.set_volume(self.volume);
            let mut c = ff(&self.root);
            let mut p = Process(
                c.args(["-v", "error", "-ss", &at.to_string(), "-i"])
                    .arg(&self.src)
                    .args([
                        "-t",
                        &(self.until - at).to_string(),
                        "-map",
                        &format!("0:a:{}", self.track),
                        "-vn",
                        "-af",
                        "aresample=async=1:first_pts=0",
                        "-ac",
                        "2",
                        "-ar",
                        "48000",
                        "-f",
                        "s16le",
                        "pipe:1",
                    ])
                    .stderr(Stdio::null())
                    .stdout(Stdio::piped())
                    .spawn()?,
            );
            let (tx, chunks) = mpsc::sync_channel(5);
            let clock = Arc::new(Clock::default());
            sink.append(PcmStream {
                chunks,
                chunk: vec![].into_iter(),
                silent: false,
                rate: (PCM_RATE as f32 * self.speed) as u32,
                clock: clock.clone(),
            });
            self.clock = Some(clock);
            self.sink = Some(sink);
            thread::spawn(move || {
                let mut pipe = p.0.stdout.take().unwrap();
                let mut buf = [0; 9600];
                while !stop.load(Ordering::Relaxed) {
                    let mut n = 0;
                    while n < buf.len() {
                        match pipe.read(&mut buf[n..]) {
                            Ok(0) | Err(_) => break,
                            Ok(k) => n += k,
                        }
                    }
                    n -= n % 4;
                    if n == 0 {
                        break;
                    }
                    let mut samples = buf[..n]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .copied()
                        .map(i16::from_le_bytes)
                        .collect::<Vec<_>>();
                    // Do not block, the device may stop reading at any time.
                    while let Err(mpsc::TrySendError::Full(rest)) = tx.try_send(samples) {
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        samples = rest;
                        thread::sleep(Duration::from_millis(8));
                    }
                }
            });
        }
        self.video(true);
        self.playing = true;
        self.base = at;
        self.since = Instant::now();
        Ok(())
    }
    pub fn tick(&mut self, ctx: &egui::Context) {
        if self.playing {
            if let Some(s) = &self.sink {
                s.set_volume(self.volume);
            }
            if let Some(clock) = self.clock.clone() {
                let ended = clock.ended.load(Ordering::Relaxed);
                let heard = clock.samples.load(Ordering::Relaxed) / 2;
                let at = self.base + heard as f64 / PCM_RATE as f64;
                if at > self.at {
                    self.at = at;
                    self.since = Instant::now();
                }
                if ended {
                    // The audio track may be shorter than the video.
                    self.base = at;
                    self.since = Instant::now();
                    self.clock = None;
                } else if self.since.elapsed() > Duration::from_secs(10) {
                    self.pause();
                }
            } else {
                let elapsed = self.since.elapsed().as_secs_f64() * self.speed as f64;
                self.at = self.base + elapsed;
            }
            if self.at >= self.until {
                self.at = self.until;
                self.pause();
            }
        }
        if self.playing || self.frames.is_some() {
            ctx.request_repaint_after(Duration::from_millis(24));
        }
        while let Some(rx) = &self.frames {
            let (t, data) = match self.future.take().map(Ok).unwrap_or_else(|| rx.try_recv()) {
                Ok(f) => f,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => {
                    self.frames = None;
                    break;
                }
            };
            if t > self.at + 0.02 {
                self.future = Some((t, data));
                break;
            }
            let img = egui::ColorImage::from_rgb([W, H], &data);
            if let Some(tx) = &mut self.texture {
                tx.set(img, egui::TextureOptions::LINEAR);
            } else {
                self.texture = Some(ctx.load_texture("preview", img, egui::TextureOptions::LINEAR));
            }
        }
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.pause()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn stream(capacity: usize) -> (mpsc::SyncSender<Vec<i16>>, PcmStream) {
        let (tx, chunks) = mpsc::sync_channel(capacity);
        let stream = PcmStream {
            chunks,
            chunk: vec![].into_iter(),
            silent: false,
            rate: PCM_RATE,
            clock: Default::default(),
        };
        (tx, stream)
    }
    #[test]
    fn playback_clock_counts_only_real_samples() {
        let (tx, mut s) = stream(2);
        let clock = s.clock.clone();
        let heard = || clock.samples.load(Ordering::Relaxed);
        // Nothing decoded yet. Data arriving within a silent frame waits for the next one.
        assert_eq!(s.next(), Some(0));
        tx.send(vec![1, 2]).unwrap();
        assert_eq!((s.next(), heard()), (Some(0), 0));
        assert_eq!((s.next(), s.next(), heard()), (Some(1), Some(2), 2));
        assert_eq!((s.next(), s.next(), heard()), (Some(0), Some(0), 2));
        tx.send(vec![3, 4]).unwrap();
        drop(tx);
        assert_eq!(s.by_ref().collect::<Vec<_>>(), [3, 4]);
        assert!(clock.ended.load(Ordering::Relaxed) && heard() == 4);
    }
    #[test]
    #[ignore = "Requires an audio output device, plays silently"]
    fn playhead_follows_the_device() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let ctx = egui::Context::default();
        let mut p = Player::new(root);
        p.open(&root.join("tests/fixtures/english.wav"), 0)?;
        p.volume = 0.;
        for speed in [1., 2.] {
            p.speed = speed;
            p.at = 2.;
            p.play(p.info.duration)?;
            let begin = Instant::now();
            while p.at <= 2. && begin.elapsed() < Duration::from_secs(5) {
                p.tick(&ctx);
                thread::sleep(Duration::from_millis(2));
            }
            let (delay, from, start) = (begin.elapsed(), p.at, Instant::now());
            while start.elapsed() < Duration::from_secs(2) {
                p.tick(&ctx);
                thread::sleep(Duration::from_millis(5));
            }
            let rate = (p.at - from) / start.elapsed().as_secs_f64();
            println!("speed {speed}: first sound after {delay:?}, measured rate {rate:.3}");
            assert!(p.playing && (rate / speed as f64 - 1.).abs() < 0.04);
        }
        // Playback stops at the requested end.
        p.speed = 1.;
        p.at = 1.;
        p.play(1.5)?;
        let begin = Instant::now();
        while p.playing && begin.elapsed() < Duration::from_secs(5) {
            p.tick(&ctx);
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!p.playing && p.at == 1.5);
        Ok(())
    }
}
