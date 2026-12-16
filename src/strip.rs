//! A bounded strip of keyframes or audio peaks for the two trim handles.
use crate::media::{ff, stop_flag, Player, Process, Stop};
use anyhow::{ensure, Result};
use eframe::egui::*;
use std::{
    io::Read,
    path::Path,
    process::Stdio,
    sync::{atomic::Ordering, mpsc},
    thread,
    time::Duration,
};

const FRAMES: usize = 9;
const BINS: usize = 560;
pub struct Strip {
    stop: Stop,
    receiver: Option<mpsc::Receiver<(usize, ColorImage)>>,
    textures: Vec<(usize, TextureHandle)>,
    columns: usize,
}
impl Strip {
    pub fn new(player: &Player) -> Self {
        let root = player.root.clone();
        let path = player.src.clone();
        let info = player.info.clone();
        let track = player.track;
        let (tx, rx) = mpsc::channel();
        let stop = stop_flag();
        let cancel = stop.clone();
        let columns = if info.video { FRAMES } else { 1 };
        thread::spawn(move || {
            if info.video {
                for i in 0..FRAMES {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let t = (i as f64 + 0.5) * info.duration / FRAMES as f64;
                    if let Ok(img) = frame(&root, &path, t) {
                        if tx.send((i, img)).is_err() {
                            break;
                        }
                    }
                }
            } else if let Ok(img) = wave(&root, &path, info.duration, track, &cancel) {
                let _ = tx.send((0, img));
            }
        });
        Self {
            stop,
            receiver: Some(rx),
            textures: vec![],
            columns,
        }
    }
    pub fn paint(&mut self, u: &Ui, rect: Rect) {
        if let Some(rx) = &self.receiver {
            loop {
                match rx.try_recv() {
                    Ok((i, img)) => self
                        .textures
                        .push((i, u.ctx().load_texture("片段", img, TextureOptions::LINEAR))),
                    Err(mpsc::TryRecvError::Empty) => {
                        u.ctx().request_repaint_after(Duration::from_millis(80));
                        break;
                    }
                    Err(_) => {
                        self.receiver = None;
                        break;
                    }
                }
            }
        }
        let w = rect.width() / self.columns as f32;
        for (i, tx) in &self.textures {
            let r = Rect::from_min_size(rect.min + vec2(*i as f32 * w, 0.), vec2(w, rect.height()));
            u.painter().image(
                tx.id(),
                r,
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
        }
    }
}
impl Drop for Strip {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub fn frame(root: &Path, src: &Path, time: f64) -> Result<ColorImage> {
    let out = ff(root)
        .args(["-v", "error", "-ss", &time.to_string(), "-i"])
        .arg(src)
        .args([
            "-map",
            "0:V:0",
            "-frames:v",
            "1",
            "-vf",
            "scale=132:112:force_original_aspect_ratio=increase,crop=132:112",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .output()?;
    ensure!(out.stdout.len() == 132 * 112 * 3, "无法读取缩略图");
    Ok(ColorImage::from_rgb([132, 112], &out.stdout))
}
pub fn wave(
    root: &Path,
    src: &Path,
    duration: f64,
    track: usize,
    stop: &Stop,
) -> Result<ColorImage> {
    let mut p = Process(
        ff(root)
            .args(["-v", "error", "-i"])
            .arg(src)
            .args([
                "-map",
                &format!("0:a:{track}"),
                "-vn",
                "-ac",
                "1",
                "-ar",
                "8000",
                "-f",
                "u8",
                "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let mut pipe = p.0.stdout.take().unwrap();
    let mut buf = [0u8; 16384];
    let mut sample = 0usize;
    let mut peaks = [0u8; BINS];
    let total = (duration * 8000.).ceil().max(1.) as usize;
    loop {
        crate::media::check(stop)?;
        let count = pipe.read(&mut buf)?;
        if count == 0 {
            break;
        }
        for &x in &buf[..count] {
            let i = (sample * BINS / total).min(BINS - 1);
            peaks[i] = peaks[i].max(x.abs_diff(128));
            sample += 1;
        }
    }
    ensure!(sample > 0, "没有音频采样");
    let mut img = ColorImage::new([BINS, 56], Color32::from_rgb(54, 50, 49));
    for (x, v) in peaks.into_iter().enumerate() {
        let h = (26. * (v as f32 / 128.).sqrt()) as usize;
        for y in 27 - h..=28 + h {
            img[(x, y)] = Color32::from_rgb(255, 200, 165);
        }
    }
    Ok(img)
}
