use crate::{doc::*, formats, timeline::clipped};
use anyhow::{bail, ensure, Context, Result};
use eframe::egui;
use std::{
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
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
        exe = files(&root.join(".venv/Lib/site-packages/imageio_ffmpeg/binaries"))
            .into_iter()
            .find(|p| ext(p) == "exe" && name(p).starts_with("ffmpeg-"))
            .or_else(|| {
                crate::root()
                    .ok()
                    .map(|p| p.join("runtime-native/ffmpeg.exe"))
                    .filter(|p| p.is_file())
            })
            .unwrap_or_else(|| "ffmpeg.exe".into());
    }
    let mut c = cmd(exe);
    c.args(["-nostdin", "-hide_banner"]);
    c
}
pub fn audio_only(p: &Path) -> bool {
    matches!(
        ext(p).as_str(),
        "mp3" | "wav" | "flac" | "m4a" | "ogg" | "opus" | "aac" | "wma" | "aiff" | "mka"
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
        )
}
#[derive(Default, Debug, Clone)]
pub struct Info {
    pub duration: f64,
    pub video: bool,
    pub tracks: usize,
    pub kbps: u32,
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
    let tracks = s
        .lines()
        .filter(|l| l.contains("Stream #") && l.contains("Audio:"))
        .count();
    let video = !audio_only(path)
        && s.lines()
            .any(|l| l.contains("Stream #") && l.contains("Video:") && !l.contains("attached pic"));
    ensure!(duration > 0. && (tracks > 0 || video), "没有可播放的轨道");
    Ok(Info {
        duration,
        video,
        tracks,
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
    check(stop)?;
    let log = tempfile::tempfile()?;
    let mut p = Process(
        c.stdout(Stdio::null())
            .stderr(log.try_clone()?)
            .spawn()
            .context("无法启动 FFmpeg")?,
    );
    loop {
        check(stop)?;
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
    pub track: usize,
}
pub fn encode(root: &Path, doc: &Doc, src: &Path, e: &Export, stop: &Stop) -> Result<()> {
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
    if e.burn {
        ensure!(video, "只有 MP4 可以烧录字幕");
        let ass = formats::render(&clipped, &e.mode, "ass", &doc.options)?;
        fs::write(work.path().join("caption.ass"), ass)?;
    }
    let temp = work.path().join(format!("output.{suffix}"));
    let opts = &doc.options["video_export"];
    let hw = text(opts, "encoder") != "cpu";
    let encode_once = |gpu: bool| -> Result<()> {
        let mut c = ff(root);
        c.current_dir(work.path())
            .args([
                "-y",
                "-v",
                "error",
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
            if e.burn {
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
                if gpu { "p4" } else { "fast" },
            ]);
            match text(opts, "rate_mode") {
                "source" | "bitrate" => {
                    let rate = if text(opts, "rate_mode") == "source" {
                        info.kbps.saturating_sub(160).max(128)
                    } else {
                        number(opts, "video_bitrate", 4000.) as u32
                    };
                    c.args(["-b:v", &format!("{rate}k")]);
                }
                _ => {
                    c.args([
                        if gpu { "-cq" } else { "-crf" },
                        &format!("{}", number(opts, "crf", 20.).clamp(10., 40.)),
                    ]);
                }
            }
        }
        if !video || info.tracks > 0 && text(opts, "audio_mode") != "none" {
            let all = video && text(opts, "audio_track") == "all";
            let audio_map = if all {
                "0:a".to_owned()
            } else {
                format!("0:a:{}", e.track)
            };
            c.args(["-map", &audio_map]);
            if video && text(opts, "audio_mode") == "copy" {
                c.args(["-c:a", "copy"]);
            } else {
                c.args(["-af", "aresample=async=1:first_pts=0,apad"]);
                match suffix.as_str() {
                    "mp3" => {
                        c.args(["-c:a", "libmp3lame", "-q:a", "2"]);
                    }
                    "wav" => {
                        c.args(["-c:a", "pcm_s16le"]);
                    }
                    "flac" => {
                        c.args(["-c:a", "flac"]);
                    }
                    _ => {
                        c.args([
                            "-c:a",
                            "aac",
                            "-b:a",
                            &format!("{}k", number(opts, "audio_bitrate", 192.).clamp(64., 320.)),
                        ]);
                    }
                }
            }
        }
        if video || suffix == "m4a" {
            c.args(["-movflags", "+faststart"]);
        }
        execute(c.arg(&temp), stop)
    };
    if video && hw {
        if encode_once(true).is_err() {
            check(stop)?;
            encode_once(false)?;
        }
    } else {
        encode_once(false)?;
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
    Ok(())
}

const W: usize = 768;
const H: usize = 432;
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
    frames: Option<mpsc::Receiver<(f64, Vec<u8>)>>,
    future: Option<(f64, Vec<u8>)>,
    stop: Stop,
    base: f64,
    since: Instant,
    sink: Option<Arc<rodio::Sink>>,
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
            frames: None,
            future: None,
            stop: stop_flag(),
            base: 0.,
            since: Instant::now(),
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
            let sink = Arc::new(rodio::Sink::try_new(&self.device.as_ref().unwrap().1)?);
            sink.set_volume(self.volume);
            sink.set_speed(self.speed);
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
            self.sink = Some(sink.clone());
            thread::spawn(move || {
                let mut pipe = p.0.stdout.take().unwrap();
                let mut buf = [0; 9600];
                while !stop.load(Ordering::Relaxed) {
                    if sink.len() >= 5 {
                        thread::sleep(Duration::from_millis(8));
                        continue;
                    }
                    let mut n = 0;
                    while n < buf.len() {
                        match pipe.read(&mut buf[n..]) {
                            Ok(0) | Err(_) => break,
                            Ok(k) => n += k,
                        }
                    }
                    if n == 0 {
                        break;
                    }
                    let samples = buf[..n]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .copied()
                        .map(i16::from_le_bytes)
                        .collect::<Vec<_>>();
                    sink.append(rodio::buffer::SamplesBuffer::new(2, 48000, samples));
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
            let elapsed = self.since.elapsed().as_secs_f64() * self.speed as f64;
            self.at = self.base + elapsed;
            if self.at >= self.until || elapsed > self.until - self.base + 1.0 {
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
