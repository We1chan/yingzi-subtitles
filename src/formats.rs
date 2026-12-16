use crate::{doc::*, timeline::guess};
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::{fmt::Write, fs, path::Path};
pub fn read_srt(p: &Path) -> Result<Vec<Cue>> {
    let bytes = fs::read(p)?;
    let encoding = encoding_rs::Encoding::for_bom(&bytes)
        .map(|x| x.0)
        .unwrap_or(if std::str::from_utf8(&bytes).is_ok() {
            encoding_rs::UTF_8
        } else {
            encoding_rs::GB18030
        });
    let (s, _, err) = encoding.decode(&bytes);
    ensure!(!err, "无法读取字幕编码");
    let blank = regex::Regex::new(r"\n\s*\n")?;
    let tags = regex::Regex::new(r"(?i)</?(?:i|u|b|font|s)(?:\s[^>]*)?>")?;
    let mut out = vec![];
    for part in blank.split(s.replace('\r', "").trim()) {
        let mut lines = part.lines();
        let mut line = lines.next().unwrap_or("");
        if !line.contains("-->") {
            line = lines.next().unwrap_or("");
        }
        let (start, end) = line.split_once("-->").context("SRT 时间行无效")?;
        let body = tags
            .replace_all(&lines.collect::<Vec<_>>().join("\n"), "")
            .to_string();
        out.push(Cue::new(
            parse_time(start)?,
            parse_time(end.split_whitespace().next().unwrap_or(""))?,
            &body,
            guess(&body),
        ));
    }
    ensure!(!out.is_empty(), "空字幕");
    validate(&out)?;
    Ok(out)
}
fn color(s: &str, alpha: u8) -> String {
    let rgb = u32::from_str_radix(s.trim_start_matches('#'), 16).unwrap_or(0xffffff);
    format!(
        "&H{alpha:02X}{:02X}{:02X}{:02X}",
        rgb & 255,
        (rgb >> 8) & 255,
        (rgb >> 16) & 255
    )
}
fn ass_clock(ms: i64) -> String {
    let n = ms / 10;
    format!(
        "{}:{:02}:{:02}.{:02}",
        n / 360000,
        n / 6000 % 60,
        n / 100 % 60,
        n % 100
    )
}
fn literal(s: &str) -> String {
    s.replace('\\', "＼")
        .replace('{', "｛")
        .replace('}', "｝")
        .replace('\r', "")
        .replace('\n', r"\N")
}
fn ass(c: &[Cue], mode: &str, style: &Value, colors: &Value) -> String {
    let font = text(style, "font_family").replace([',', '\r', '\n'], " ");
    let font = if font.trim().is_empty() {
        "Microsoft YaHei"
    } else {
        font.as_str()
    };
    let size = number(style, "font_size", 30.).clamp(8., 120.);
    let size2 = number(style, "translation_size", 30.).clamp(8., 120.);
    let alpha = (255. * (1. - number(style, "opacity", 100.).clamp(0., 100.) / 100.)).round() as u8;
    let rgb = |k: &str, default: &str| color(style[k].as_str().unwrap_or(default), alpha);
    let fg = rgb("color", "ffffff");
    let tr = rgb("translation_color", "ffe0a3");
    let background = number(style, "background_opacity", 0.).clamp(0., 100.);
    let border = if background > 0. { 3 } else { 1 };
    let outline = if background > 0. {
        color(
            style["background_color"].as_str().unwrap_or("000000"),
            (255. * (1. - background / 100.)).round() as u8,
        )
    } else {
        rgb("outline_color", "161210")
    };
    let shadow = rgb("shadow_color", "000000");
    let align = match text(style, "alignment") {
        "left" => 1,
        "right" => 3,
        _ => 2,
    };
    let ang = number(style, "rotation", 0.);
    let width = number(style, "width", 90.).clamp(10., 100.);
    let x = (number(style, "x", 50.)
        + match align {
            1 => -width / 2.,
            3 => width / 2.,
            _ => 0.,
        })
    .clamp(0., 100.)
        * 12.8;
    let y = number(style, "y", 95.).clamp(0., 100.) * 7.2;
    let margin = ((100. - width) * 6.4).round() as i32;
    let mut s=format!("[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\nScaledBorderAndShadow: yes\nWrapStyle: 0\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Main,{font},{size},{fg},{tr},{outline},{shadow},{},{},{},0,100,100,0,{},{border},{},{},{align},{margin},{margin},0,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        -(flag(style,"bold",true) as i32),-(flag(style,"italic",false) as i32),-(flag(style,"underline",false) as i32),-ang,number(style,"outline",2.),number(style,"shadow",2.));
    for q in c {
        let mut body = String::new();
        if !q.speaker.is_empty() {
            let col = color(colors[&q.speaker].as_str().unwrap_or("8adfd2"), alpha);
            write!(
                &mut body,
                "{{\\1c&H{}&}}{}  {{\\1c&H{}&}}",
                &col[4..],
                literal(&q.speaker),
                &fg[4..]
            )
            .unwrap();
        }
        if mode != "translated" || q.translation.trim().is_empty() {
            body += &literal(&q.text);
        }
        if mode != "original"
            && !q.translation.trim().is_empty()
            && (mode == "translated" || q.text != q.translation)
        {
            if mode != "translated" {
                body += r"\N";
            }
            write!(
                &mut body,
                "{{\\fs{size2}\\1c&H{}&}}{}",
                &tr[4..],
                literal(&q.translation)
            )
            .unwrap();
        }
        writeln!(
            &mut s,
            "Dialogue: 0,{},{},Main,{},0,0,0,,{{\\pos({x:.1},{y:.1})}}{body}",
            ass_clock(ms(q.start)),
            ass_clock(ms(q.end).max(ms(q.start) + 10)),
            q.speaker.replace([',', '\r', '\n'], " ")
        )
        .unwrap();
    }
    s
}
pub fn render(c: &[Cue], mode: &str, format: &str, opts: &Value) -> Result<String> {
    validate(c)?;
    ensure!(!c.is_empty(), "没有可导出的字幕");
    ensure!(
        mode == "original" || !c.iter().any(Cue::pending),
        "仍有待翻译条目，可以先导出原文"
    );
    if format == "ass" {
        return Ok(ass(
            c,
            mode,
            &opts["subtitle_style"],
            &opts["speaker_colors"],
        ));
    }
    ensure!(matches!(format, "srt" | "vtt"), "只支持 SRT、VTT 和 ASS");
    let vtt = format == "vtt";
    let clock = |t| {
        if vtt {
            stamp(t)
        } else {
            stamp(t).replace('.', ",")
        }
    };
    let mut out = String::from(if vtt { "WEBVTT\n\n" } else { "\u{feff}" });
    for (i, q) in c.iter().enumerate() {
        let mut body = q.body(mode);
        if !q.speaker.is_empty() {
            body = format!("{}  {body}", q.speaker);
        }
        if vtt {
            body = body
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
        }
        writeln!(
            &mut out,
            "{}\n{} --> {}\n{body}\n",
            i + 1,
            clock(q.start),
            clock(q.end)
        )?;
    }
    Ok(out)
}
pub fn export(doc: &Doc, rows: &[Cue], mode: &str, path: &Path) -> Result<()> {
    ensure!(path != doc.video && path != doc.path, "不能覆盖原文件");
    let s = render(rows, mode, &ext(path), &doc.options)?;
    atomic(path, s.as_bytes())
}
