use crate::{doc::*, timeline::guess};
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::{fmt::Write, fs, path::Path};
/// Fix what other editors tolerate and describe every change.
fn repair(mut cues: Vec<Cue>) -> (Vec<Cue>, Vec<String>) {
    let mut notes = vec![];
    cues.retain(|c| {
        let keep = !c.text.trim().is_empty();
        if !keep {
            notes.push(format!("{}  移除空字幕", stamp(c.start)));
        }
        keep
    });
    if !cues.is_sorted_by_key(|c| ms(c.start)) {
        cues.sort_by_key(|c| ms(c.start));
        notes.push("按开始时间重新排序".into());
    }
    let mut out: Vec<Cue> = Vec::with_capacity(cues.len());
    for mut c in cues {
        let at = stamp(c.start);
        if ms(c.end) <= ms(c.start) {
            c.end = c.start + 1.;
            notes.push(format!("{at}  结束时间无效，改为显示 1 秒"));
        }
        match out.last_mut() {
            Some(p) if ms(c.start) == ms(p.start) => {
                p.text = format!("{}\n{}", p.text, c.text);
                p.end = p.end.max(c.end);
                notes.push(format!("{at}  合并同时出现的字幕"));
                continue;
            }
            Some(p) if ms(c.start) < ms(p.end) => {
                p.end = c.start;
                notes.push(format!("{}  提前结束，避免与下一条重叠", stamp(p.start)));
            }
            _ => {}
        }
        out.push(c);
    }
    (out, notes)
}
pub fn read_srt(p: &Path) -> Result<(Vec<Cue>, Vec<String>)> {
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
    ensure!(!s.contains('\0'), "SRT 包含无效字符");
    let br = regex::Regex::new(r"(?i)<br\s*/?>")?;
    let entity = regex::Regex::new(r"&(#[xX][0-9a-fA-F]+|#\d+|[a-zA-Z]+);")?;
    let time = regex::Regex::new(
        r"^\s*\d+:[0-5]\d:[0-5]\d[,.]\d{3}\s*-->\s*\d+:[0-5]\d:[0-5]\d[,.]\d{3}(?:\s+.*)?$",
    )?;
    let blank = regex::Regex::new(r"\n\s*\n")?;
    let tags = regex::Regex::new(r"(?i)</?(?:i|u|b|font|s)(?:\s[^>]*)?>")?;
    let mut out = vec![];
    for part in blank.split(s.replace("\r\n", "\n").replace('\r', "\n").trim()) {
        let mut lines = part.lines();
        let mut line = lines.next().unwrap_or("");
        if line.trim().bytes().all(|b| b.is_ascii_digit()) {
            line = lines.next().unwrap_or("");
        }
        ensure!(
            time.is_match(line),
            "SRT 第 {} 段时间格式无效",
            out.len() + 1
        );
        let (start, end) = line.split_once("-->").context("SRT 时间行无效")?;
        let raw = lines.collect::<Vec<_>>();
        ensure!(
            !raw.iter().any(|l| time.is_match(l)),
            "SRT 第 {} 段缺少分隔空行",
            out.len() + 1
        );
        let clean = tags
            .replace_all(&br.replace_all(&raw.join("\n"), "\n"), "")
            .trim()
            .to_string();
        let body = entity.replace_all(&clean, |c: &regex::Captures<'_>| {
            let k = &c[1];
            let ch = match k {
                "amp" => Some('&'),
                "gt" => Some('>'),
                "lt" => Some('<'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{a0}'),
                "hellip" => Some('…'),
                "mdash" => Some('—'),
                "ndash" => Some('–'),
                "ldquo" => Some('“'),
                "rdquo" => Some('”'),
                "lsquo" => Some('‘'),
                "rsquo" => Some('’'),
                _ => k
                    .strip_prefix('#')
                    .and_then(|s| {
                        if let Some(hex) = s.strip_prefix(['x', 'X']) {
                            u32::from_str_radix(hex, 16).ok()
                        } else {
                            s.parse().ok()
                        }
                    })
                    .and_then(char::from_u32)
                    .filter(|x| *x != '\0'),
            };
            ch.map(|x| x.to_string())
                .unwrap_or_else(|| c[0].to_string())
        });
        out.push(Cue::new(
            parse_time(start)?,
            parse_time(end.split_whitespace().next().unwrap_or(""))?,
            &body,
            guess(&body),
        ));
    }
    let (mut out, notes) = repair(out);
    ensure!(!out.is_empty(), "空字幕");
    let combined = out
        .iter()
        .map(|x| x.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let lang = match guess(&combined) {
        "English" if !combined.chars().any(|c| c.is_ascii_alphabetic()) => "",
        other => other,
    };
    for c in &mut out {
        c.language = lang.to_string();
    }
    validate(&out)?;
    Ok((out, notes))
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
// The lower half is safe only for short, unrotated captions. Keep the full canvas
// for tall, narrow, wrapped or rotated layouts.
pub fn can_crop(c: &[Cue], opts: &Value) -> bool {
    let s = &opts["subtitle_style"];
    let size = number(s, "font_size", 30.).max(number(s, "translation_size", 30.));
    let width = 12.8 * number(s, "width", 90.);
    size <= 44.
        && number(s, "rotation", 0.) == 0.
        && number(s, "y", 95.) >= 85.
        && c.iter().all(|q| {
            [&q.text, &q.translation].iter().all(|line| {
                !line.contains('\n')
                    && ((line.chars().count() + q.speaker.chars().count()) as f64 + 2.) * size * 1.2
                        < width
            })
        })
}
pub fn burn_script(c: &[Cue], mode: &str, opts: &Value, crop: bool) -> Result<String> {
    validate(c)?;
    ensure!(!c.is_empty(), "没有可烧录的字幕");
    ensure!(
        mode == "original" || !c.iter().any(Cue::pending),
        "仍有待翻译条目，可以先导出原文"
    );
    Ok(ass(
        c,
        mode,
        &opts["subtitle_style"],
        &opts["speaker_colors"],
        crop,
    ))
}
fn rounded_rect(w: f64, h: f64, r: f64) -> String {
    let r = r.min(w / 2.).min(h / 2.);
    let a = w - r;
    let b = h - r;
    let k = r * 0.448;
    let c = w - k;
    let d = h - k;
    format!("m {r} 0 l {a} 0 b {c} 0 {w} {k} {w} {r} l {w} {b} b {w} {d} {c} {h} {a} {h} l {r} {h} b {k} {h} 0 {d} 0 {b} l 0 {r} b 0 {k} {k} 0 {r} 0")
}
fn ass(c: &[Cue], mode: &str, style: &Value, colors: &Value, crop: bool) -> String {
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
    let border = 1;
    let outline = rgb("outline_color", "161210");
    let pad = number(style, "padding", 10.).clamp(0., 40.);
    let radius = number(style, "radius", 8.).clamp(0., 40.);
    let gap = number(style, "line_spacing", 5.).clamp(0., 40.);
    let bg = color(
        style["background_color"].as_str().unwrap_or("211A17"),
        255 - ((255 - alpha) as f64 * background / 100.).round() as u8,
    );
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
    let height = if crop { 360 } else { 720 };
    let y = number(style, "y", 95.).clamp(0., 100.) * 7.2 - (720 - height) as f64;
    let margin = ((100. - width) * 6.4).round() as i32;
    let mut s=format!("[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: {height}\nScaledBorderAndShadow: yes\nWrapStyle: 0\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Main,{font},{size},{fg},{tr},{outline},{shadow},{},{},{},0,100,100,0,{},{border},{},{},{align},{margin},{margin},0,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        -(flag(style,"bold",true) as i32),-(flag(style,"italic",false) as i32),-(flag(style,"underline",false) as i32),-ang,number(style,"outline",2.),number(style,"shadow",2.));
    for q in c {
        let start = ass_clock(ms(q.start));
        let end = ass_clock(ms(q.end).max(ms(q.start) + 10));
        let actor = q.speaker.replace([',', '\r', '\n'], " ");
        let mut rows = vec![];
        let mut add = |line: &str, sz: f64, colour: &str| {
            for line in line.lines() {
                let mut body = String::new();
                let mut measured = 0.;
                if rows.is_empty() && !q.speaker.is_empty() {
                    let col = color(colors[&q.speaker].as_str().unwrap_or("8adfd2"), alpha);
                    write!(
                        &mut body,
                        "{{\\1c&H{}&}}{}  ",
                        &col[4..],
                        literal(&q.speaker)
                    )
                    .unwrap();
                    measured = (q.speaker.chars().count() + 1) as f64 * sz;
                }
                measured += line
                    .chars()
                    .map(|ch| if ch.is_ascii() { 0.56 } else { 1. })
                    .sum::<f64>()
                    * sz;
                write!(
                    &mut body,
                    "{{\\fs{sz}\\1c&H{}&}}{}",
                    &colour[4..],
                    literal(line)
                )
                .unwrap();
                let lines = (measured / (width * 12.8)).ceil().max(1.);
                rows.push((body, measured.min(width * 12.8), sz * 1.12 * lines));
            }
        };
        if mode != "translated" || q.translation.trim().is_empty() {
            add(&q.text, size, &fg);
        }
        if mode != "original"
            && !q.translation.trim().is_empty()
            && (mode == "translated" || q.text != q.translation)
        {
            add(&q.translation, size2, &tr);
        }
        if background > 0. {
            let w = (rows.iter().map(|r| r.1).fold(0., f64::max) + 2. * pad).ceil();
            let h = (rows.iter().map(|r| r.2).sum::<f64>()
                + gap * rows.len().saturating_sub(1) as f64
                + 2. * pad)
                .ceil();
            let left = match align {
                1 => x - pad,
                3 => x - w + pad,
                _ => x - w / 2.,
            };
            let top = y - h + pad;
            let shape = rounded_rect(w, h, radius);
            writeln!(&mut s,"Dialogue: 0,{start},{end},Main,,0,0,0,,{{\\an7\\pos({left:.1},{top:.1})\\org({x:.1},{y:.1})\\bord0\\shad0\\1c&H{}&\\1a&H{}&\\p1}}{shape}{{\\p0}}",&bg[4..],&bg[2..4]).unwrap();
        }
        let mut bottom = y;
        for (body, _, h) in rows.into_iter().rev() {
            writeln!(&mut s,"Dialogue: 1,{start},{end},Main,{actor},0,0,0,,{{\\pos({x:.1},{bottom:.1})\\org({x:.1},{y:.1})}}{body}").unwrap();
            bottom -= h + gap;
        }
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
            false,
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
