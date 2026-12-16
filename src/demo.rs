//! The same sample text and media as tools/preview_ui.py and tools/preview_projects.py.
//! No user projects, API keys or existing model installations are opened.
use crate::{
    doc::{Cue, Doc},
    media,
    studio::{Page, Studio},
};
use anyhow::Result;
use serde_json::json;
use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime},
};

fn video(path: &Path, color: &str, duration: u32) -> Result<()> {
    let mut cmd = media::ff(&crate::root()?);
    cmd.args([
        "-v",
        "error",
        "-f",
        "lavfi",
        "-i",
        &format!("color=c={color}:s=640x360:r=24:d={duration}"),
    ]);
    if duration > 1 {
        cmd.args([
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=220:duration=24",
            "-c:a",
            "aac",
        ]);
    }
    media::execute(
        cmd.args([
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(path),
        &media::stop_flag(),
    )
}

fn projects(s: &mut Studio) -> Result<()> {
    for (i, (title, color, count)) in [
        ("夏日回忆 · 第 2 期", "0x255E73", 120),
        ("赛事集锦 · 字幕校对", "0x64742B", 86),
        ("课程分享 · 中文字幕", "0x94663F", 42),
    ]
    .into_iter()
    .enumerate()
    {
        let src = s.root.join(format!("{title}.mp4"));
        video(&src, color, 1)?;
        let mut doc = Doc::create(&s.root, &src, json!({"bilingual":true}))?;
        for j in 0..count {
            let mut c = Cue::new(j as f64 * 2., j as f64 * 2. + 1.5, "字幕示例", "English");
            if i != 1 || j < 70 {
                c.translation = "翻译示例".into();
            }
            doc.cues.push(c);
        }
        doc.status = "edited".into();
        doc.save()?;
        fs::File::options()
            .write(true)
            .open(&doc.path)?
            .set_modified(SystemTime::now() - Duration::from_secs(i as u64 * 86400))?;
    }
    let blank = Doc::create(&s.root, Path::new(""), json!({}))?;
    fs::rename(&blank.path, blank.folder().join("下一个故事.yingziproj"))?;
    s.page = Page::Home;
    s.refresh();
    s.home_index = 1;
    Ok(())
}
pub fn prepare(s: &mut Studio, page: &str) -> Result<()> {
    s.preview = true;
    if page == "home" {
        return projects(s);
    }
    let src = s.root.join("sample.mp4");
    video(&src, "0x242526", 24)?;
    let mut p = Doc::create(
        &s.root,
        &src,
        json!({"bilingual":true,"export_mode":"bilingual","language":"English"}),
    )?;
    for (i, (a, b)) in [
        ("Every voice deserves to be heard.", "让每一句，都有字幕。"),
        (
            "Start with a video. We will handle the subtitles.",
            "导入视频，即可开始生成字幕。",
        ),
        (
            "Click a line to find the right moment.",
            "点击字幕，定位对应画面。",
        ),
        ("Make every word sound natural.", "逐句校对，让表达更自然。"),
        (
            "Choose the style that fits your story.",
            "选择适合视频的字幕样式。",
        ),
        (
            "Your subtitles are ready to share.",
            "校对完成，导出你的作品。",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let mut c = Cue::new(i as f64 * 4., i as f64 * 4. + 3.5, a, "English");
        c.translation = b.into();
        p.cues.push(c);
    }
    p.status = "complete".into();
    p.editor["position_ms"] = json!(1000);
    p.save()?;
    s.open(p)?;
    s.selected.clear();
    s.info("界面演示 · 示例字幕，仅用于预览布局");
    match page {
        "queue" => s.page = Page::Queue,
        "settings" => s.page = Page::Settings,
        "generate" => s.tab = 0,
        "export" => s.tab = 2,
        "edit" => {
            s.selected.insert(0);
            s.draft();
        }
        "clip" => {
            s.clip(false)?;
            s.clip = [2., 9.];
        }
        _ => {}
    }
    Ok(())
}
