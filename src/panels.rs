use crate::{
    api::{self, ASR, LLM},
    doc::*,
    formats,
    media::*,
    studio::*,
    timeline::*,
    ui::*,
};
use anyhow::{ensure, Result};
use eframe::egui::*;
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs};

fn disclosure(u: &mut Ui, label: &str) -> bool {
    let id = u.make_persistent_id(label);
    let mut expanded = u.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    let response = u.add_sized(
        [u.available_width(), 36.],
        Button::new("").fill(Color32::from_rgb(247, 245, 242)),
    );
    u.painter().text(
        response.rect.left_center() + vec2(12., 0.),
        Align2::LEFT_CENTER,
        format!("{}   {label}", if expanded { "－" } else { "＋" }),
        FontId::proportional(13.),
        Color32::from_rgb(98, 85, 75),
    );
    if response.clicked() {
        expanded = !expanded;
        u.data_mut(|d| d.insert_temp(id, expanded));
    }
    expanded
}
fn combo(u: &mut Ui, v: &mut Value, key: &str, choices: &[(&str, &str)]) {
    let val = text(v, key).to_owned();
    let label = choices
        .iter()
        .find(|x| x.0 == val)
        .map(|x| x.1)
        .unwrap_or(choices[0].1);
    ComboBox::from_id_salt(key)
        .width(u.available_width())
        .selected_text(label)
        .show_ui(u, |u| {
            for &(k, t) in choices {
                if u.selectable_label(val == k, t).clicked() {
                    v[key] = json!(k);
                }
            }
        });
}
fn choose(u: &mut Ui, v: &mut Value, key: &str, label: &str, choices: &[(&str, &str)]) {
    u.horizontal(|u| {
        u.label(label);
        right(u, |u| {
            let mut value = text(v, key).to_owned();
            let title = choices
                .iter()
                .find(|x| x.0 == value)
                .map(|x| x.1)
                .unwrap_or(choices[0].1);
            ComboBox::from_id_salt(key)
                .width(133.)
                .selected_text(title)
                .show_ui(u, |u| {
                    for &(k, t) in choices {
                        if u.selectable_value(&mut value, k.into(), t).clicked() {
                            v[key] = json!(k);
                        }
                    }
                });
        });
    });
}
fn field(u: &mut Ui, v: &mut Value, key: &str, label: &str) {
    let mut t = text(v, key).to_owned();
    let r = u.add(
        TextEdit::singleline(&mut t)
            .id_salt(key)
            .desired_width(f32::INFINITY)
            .hint_text(label),
    );
    if r.changed() {
        v[key] = json!(t);
    }
}
fn num(
    u: &mut Ui,
    v: &mut Value,
    key: &str,
    label: &str,
    default: f64,
    limits: std::ops::RangeInclusive<f64>,
    step: f64,
) {
    let mut n = number(v, key, default);
    u.horizontal(|u| {
        u.label(label);
        right(u, |u| {
            if u.add(
                DragValue::new(&mut n)
                    .speed(step)
                    .range(limits)
                    .max_decimals(if step >= 1. { 0 } else { 5 }),
            )
            .changed()
            {
                v[key] = if step >= 1. {
                    json!(n.round() as i64)
                } else {
                    json!(n)
                };
            }
        });
    });
}
fn color_picker(u: &mut Ui, v: &mut Value, k: &str, label: &str) {
    let mut c = Color32::from_hex(text(v, k))
        .unwrap_or(Color32::WHITE)
        .to_array();
    let mut rgb = [c[0], c[1], c[2]];
    u.horizontal(|u| {
        u.label(label);
        right(u, |u| {
            if u.color_edit_button_srgb(&mut rgb).changed() {
                c[..3].copy_from_slice(&rgb);
                v[k] = json!(format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]));
            }
        });
    });
}
fn check_box(u: &mut Ui, v: &mut Value, k: &str, label: &str, default: bool) {
    let mut checked = flag(v, k, default);
    if u.checkbox(&mut checked, label).changed() {
        v[k] = json!(checked);
    }
}
fn generation(u: &mut Ui, v: &mut Value) {
    choose(
        u,
        v,
        "language",
        "原声语言",
        &[
            ("", "自动识别"),
            ("Chinese", "中文"),
            ("Japanese", "日语"),
            ("English", "英语"),
        ],
    );
    choose(
        u,
        v,
        "recognition_backend",
        "语音识别",
        &[("local", "本机 Qwen"), ("online", "在线转写")],
    );
    check_box(u, v, "bilingual", "生成中文译文", false);
    if flag(v, "bilingual", false) {
        choose(
            u,
            v,
            "translation_backend",
            "字幕翻译",
            &[("local", "本机翻译"), ("online", "在线翻译")],
        );
    }
    let ar = text(v, "recognition_backend") == "online";
    let tr = flag(v, "bilingual", false) && text(v, "translation_backend") == "online";
    if ar || tr {
        u.colored_label(
            WARN,
            match (ar, tr) {
                (true, true) => "会发送语音、提示词和字幕文本到配置的服务。",
                (true, false) => "会发送语音和识别提示到配置的服务。",
                _ => "会发送字幕文本、术语与风格到配置的服务。",
            },
        );
    }
    u.separator();
    title(u, "分段与识别");
    choose(
        u,
        v,
        "segmentation_mode",
        "字幕分段",
        &[("smart", "智能分割"), ("fixed", "限定字数")],
    );
    if text(v, "segmentation_mode") == "fixed" {
        num(u, v, "max_chars", "每条字符上限", 30., 16.0..=100., 1.);
    }
    choose(
        u,
        v,
        "device",
        "运行设备",
        &[("auto", "自动"), ("cpu", "CPU")],
    );
    field(u, v, "context", "识别提示，可填写角色名或专有名词");
    u.collapsing("术语和翻译风格", |u| {
        for (k, label) in [
            ("translation_glossary", "人名与术语对照"),
            ("translation_prompt", "风格要求"),
        ] {
            let mut t = text(v, k).to_owned();
            if u.add(
                TextEdit::multiline(&mut t)
                    .desired_width(f32::INFINITY)
                    .desired_rows(3)
                    .hint_text(label),
            )
            .changed()
            {
                v[k] = json!(t);
            }
        }
    });
}
fn video_opts(u: &mut Ui, v: &mut Value, info: &Info, track: usize) {
    if !v.is_object() {
        *v = json!({});
    }
    if v["rate_mode"].is_null() {
        v["rate_mode"] = json!(if v["crf"].is_null() {
            "source"
        } else {
            "quality"
        });
    }
    if v["audio_track"].is_null() {
        v["audio_track"] = if flag(v, "all_audio", true) {
            json!("all")
        } else {
            json!(number(v, "track", track as f64) as usize)
        };
    }
    choose(
        u,
        v,
        "codec",
        "编码",
        &[("h264", "H.264"), ("hevc", "H.265")],
    );
    choose(
        u,
        v,
        "encoder",
        "设备",
        &[("auto", "自动"), ("nvidia", "NVENC"), ("cpu", "CPU")],
    );
    choose(
        u,
        v,
        "resolution",
        "分辨率",
        &[
            ("original", "保持原画面"),
            ("1080", "1080p 内"),
            ("720", "720p 内"),
        ],
    );
    choose(
        u,
        v,
        "rate_mode",
        "画质",
        &[
            ("source", "跟随源文件"),
            ("quality", "恒定画质"),
            ("bitrate", "自定义码率"),
        ],
    );
    if text(v, "rate_mode") == "bitrate" {
        num(u, v, "video_bitrate", "视频 kbps", 4000., 1.0..=200000., 1.);
    }
    if text(v, "rate_mode") == "quality" {
        num(u, v, "crf", "CRF / CQ", 23., 10.0..=40., 1.);
    }
    choose(
        u,
        v,
        "audio_mode",
        "音频",
        &[
            ("auto", "自动兼容"),
            ("copy", "复制音轨"),
            ("aac", "AAC"),
            ("none", "无音频"),
        ],
    );
    choose(
        u,
        v,
        "preset",
        "编码速度",
        &[
            ("medium", "均衡"),
            ("ultrafast", "最快"),
            ("fast", "快速"),
            ("slow", "精细"),
        ],
    );
    check_box(
        u,
        v,
        "crop_subtitles",
        "局部合成字幕（适合底部短字幕）",
        false,
    );
    if text(v, "audio_mode") != "none" {
        let mut items = vec![("all".to_string(), "保留全部音轨".to_string())];
        items.extend(
            info.audio
                .iter()
                .enumerate()
                .map(|(i, (codec, _))| (i.to_string(), format!("音轨 {} · {}", i + 1, codec))),
        );
        let selected = items.iter().find(|(id, _)| {
            v["audio_track"] == id.as_str()
                || v["audio_track"]
                    .as_u64()
                    .is_some_and(|n| n.to_string() == *id)
        });
        ComboBox::from_id_salt("video_audio_track")
            .width(u.available_width())
            .selected_text(selected.map(|x| x.1.as_str()).unwrap_or("重新选择音轨"))
            .show_ui(u, |u| {
                for (id, label) in &items {
                    if u.selectable_label(selected.is_some_and(|x| &x.0 == id), label)
                        .clicked()
                    {
                        v["audio_track"] = id.parse::<usize>().map_or(json!("all"), |i| json!(i));
                    }
                }
            });
        if text(v, "audio_mode") != "copy" {
            num(u, v, "audio_bitrate", "AAC kbps", 128., 64.0..=320., 1.);
            for (key, label, values) in [
                (
                    "sample_rate",
                    "AAC 采样率",
                    [(0, "跟随源音频"), (44100, "44.1 kHz"), (48000, "48 kHz")],
                ),
                (
                    "channels",
                    "AAC 声道",
                    [(0, "跟随源音频"), (1, "单声道"), (2, "立体声")],
                ),
            ] {
                let n = number(v, key, 0.) as i32;
                u.horizontal(|u| {
                    u.label(label);
                    right(u, |u| {
                        ComboBox::from_id_salt(key)
                            .width(133.)
                            .selected_text(values.iter().find(|x| x.0 == n).unwrap_or(&values[0]).1)
                            .show_ui(u, |u| {
                                for (i, t) in values {
                                    if u.selectable_label(i == n, t).clicked() {
                                        v[key] = json!(i);
                                    }
                                }
                            });
                    });
                });
            }
            hint(u, "自动模式会复制兼容音轨，仅对其他音轨应用 AAC 参数。");
        }
    }
    match info.plan(v, track) {
        Ok(plan) => hint(
            u,
            if let Some(mb) = plan.estimate(info.duration) {
                format!("视频 {} kbps · 预计 {:.1} MB", plan.kbps.unwrap(), mb)
            } else {
                "输出体积取决于画面和音轨".to_string()
            },
        ),
        Err(e) => {
            u.colored_label(WARN, e.to_string());
        }
    }
}
impl Studio {
    pub fn quick_clip(&mut self) {
        if self.busy() {
            return;
        }
        if let Some(path) = rfd::FileDialog::new().set_title("选择切片媒体").pick_file() {
            self.attempt(|s| {
                ensure!(supported(&path), "请选择音频或视频");
                s.flush()?;
                let temp = tempfile::tempdir()?;
                let d = Doc::create(temp.path(), &path, json!({"track":0}))?;
                probe(&s.root, &path)?;
                s.prior_doc = s.doc.clone();
                s.temporary = Some(temp);
                s.open(d)?;
                s.clip(false)
            });
        }
    }
    pub fn srt(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("SubRip", &["srt"])
            .pick_file()
        {
            self.attempt(|s| s.import(&path));
        }
    }
    pub fn more(&mut self, u: &mut Ui) {
        for item in [
            "导入 SRT",
            "打开工程文件夹",
            "另存工程副本",
            "重新关联媒体",
            "历史版本",
            "缓存管理",
        ] {
            if u.button(item).clicked() {
                u.close_menu();
                self.attempt(|s| {
                    s.flush()?;
                    let d = s.doc.as_ref().unwrap();
                    match item {
                        "导入 SRT" => s.srt(),
                        "打开工程文件夹" => open_folder(d.folder()),
                        "另存工程副本" => {
                            s.blank = false;
                            s.rename_project = false;
                            s.rename = format!("{} 副本", name(&d.path));
                            s.dialog = Dialog::Name;
                        }
                        "重新关联媒体" => {
                            if let Some(p) = rfd::FileDialog::new().pick_file() {
                                probe(&s.root, &p)?;
                                s.target = p;
                                s.dialog = Dialog::Relink;
                            }
                        }
                        "历史版本" => {
                            s.versions = d.versions();
                            s.dialog = Dialog::History;
                        }
                        _ => s.cache_list()?,
                    }
                    Ok(())
                });
            }
        }
    }
    pub fn selected_action(&mut self, label: &str) -> Result<()> {
        self.finish_draft()?;
        let rows = self.rows();
        ensure!(!rows.is_empty(), "请先选择字幕");
        match label {
            "导出所选片段" => self.clip(true),
            "修改字幕" => {
                self.draft();
                Ok(())
            }
            "本机重识别" => self.start(Action::Asr(rows, false)),
            "在线重识别 · 发送语音" => self.start(Action::Asr(rows, true)),
            "重译所选" | "重译所选 · 发送文本" => self.start(Action::Translate(rows)),
            "AI 校对原文" | "AI 校对 · 发送文本" => self.start(Action::Proof(rows)),
            "合并" => self.merge(),
            "拆分字幕" => self.begin_split(),
            "切换校对标记" => self.review(false),
            _ => Ok(()),
        }
    }
    pub fn row_menu(&mut self, u: &mut Ui) {
        let web = text(&self.opts, "translation_backend") == "online";
        for label in [
            "修改字幕",
            "导出所选片段",
            "本机重识别",
            "在线重识别 · 发送语音",
            if web {
                "重译所选 · 发送文本"
            } else {
                "重译所选"
            },
            if web {
                "AI 校对 · 发送文本"
            } else {
                "AI 校对原文"
            },
            "合并",
            "拆分字幕",
            "切换校对标记",
        ] {
            if u.button(label).clicked() {
                u.close_menu();
                self.attempt(|s| s.selected_action(label));
            }
        }
    }
    fn edit_panel(&mut self, u: &mut Ui) {
        if self.cues().is_empty() {
            hint(u, "先生成或导入字幕，再开始校对");
            return;
        }
        if let Some(d) = &mut self.draft {
            title(u, format!("编辑第 {} 条", d.index + 1));
            u.columns(2, |cols| {
                cols[0].text_edit_singleline(&mut d.start);
                cols[1].text_edit_singleline(&mut d.end);
            });
            hint(u, "原文");
            u.add(
                TextEdit::multiline(&mut d.cue.text)
                    .desired_width(f32::INFINITY)
                    .desired_rows(3),
            );
            hint(u, "中文译文");
            u.add(
                TextEdit::multiline(&mut d.cue.translation)
                    .desired_width(f32::INFINITY)
                    .desired_rows(3),
            );
            u.add(
                TextEdit::singleline(&mut d.cue.speaker)
                    .desired_width(f32::INFINITY)
                    .hint_text("说话人（可选）"),
            );
            hint(u, "仅改原文会清空本条旧译文。");
            u.horizontal(|u| {
                if primary(u, "保存修改") {
                    self.attempt(Self::commit);
                }
                if u.button("取消").clicked() {
                    self.draft = None;
                }
            });
            return;
        }
        title(u, "连续校对");
        let reviewed = self.cues().iter().filter(|q| q.reviewed).count();
        hint(
            u,
            format!(
                "已校对 {reviewed} / {} 条    ·    已选 {} 条",
                self.cues().len(),
                self.selected.len()
            ),
        );
        u.add(
            ProgressBar::new(reviewed as f32 / self.cues().len() as f32)
                .fill(TEAL)
                .desired_height(5.),
        );
        u.horizontal(|u| {
            if u.button("上一条").clicked() {
                self.navigate(false);
            }
            if u.button("下一条").clicked() {
                self.navigate(true);
            }
            if primary(u, "确认并下一条") {
                self.attempt(|s| s.review(true));
            }
        });
        u.horizontal(|u| {
            u.checkbox(&mut self.loop_cue, "循环当前");
            u.checkbox(&mut self.advance, "编辑后下一条");
        });
        u.separator();
        title(u, "所选字幕");
        u.horizontal_wrapped(|u| {
            for label in ["修改字幕", "合并", "拆分字幕", "切换校对标记"] {
                if u.button(label).clicked() {
                    self.attempt(|s| s.selected_action(label));
                }
            }
        });
        if wide(u, "按字幕切片") {
            self.attempt(|s| s.clip(true));
        }
        hint(u, "按住 Shift 连选，Ctrl 多选。拖动波形两端调整时间。");
        u.separator();
        title(u, "识别与校正");
        if text(&self.opts, "translation_backend") == "online" {
            u.colored_label(WARN, "重译和 AI 校对将发送原文与上下文。");
        }
        u.horizontal_wrapped(|u| {
            for label in [
                "本机重识别",
                "在线重识别 · 发送语音",
                "重译所选",
                "AI 校对原文",
            ] {
                if u.button(label).clicked() {
                    self.attempt(|s| s.selected_action(label));
                }
            }
        });
        if u.button("重新分段并预览").clicked() {
            self.attempt(|s| s.start(Action::Rebuild));
        }
        u.separator();
        u.collapsing("说话人分组与角色颜色", |u| {
            hint(
                u,
                "指定人数，在本机按每条字幕的声音聚类。短句和多人同时说话需人工核对。",
            );
            u.horizontal(|u| {
                u.add(
                    DragValue::new(&mut self.speakers)
                        .range(1..=16)
                        .suffix(" 人"),
                );
                if u.button("分析全部字幕").clicked() {
                    self.attempt(|s| s.start(Action::Speakers(s.speakers)));
                }
            });
            u.add(
                TextEdit::singleline(&mut self.speaker)
                    .hint_text("角色名称")
                    .desired_width(f32::INFINITY),
            );
            if u.button("给所选字幕设置角色").clicked() {
                let mut v = self.cues().to_vec();
                for &i in &self.selected {
                    v[i].speaker = self.speaker.trim().into();
                }
                self.attempt(|s| s.apply(v));
            }
            let names = self
                .cues()
                .iter()
                .filter(|c| !c.speaker.is_empty())
                .map(|c| c.speaker.clone())
                .collect::<BTreeSet<_>>();
            for n in names {
                u.push_id(&n, |u| {
                    color_picker(u, &mut self.opts["speaker_colors"], &n, &n);
                    if u.small_button("统一替换为上方名称").clicked() {
                        let mut c = self.cues().to_vec();
                        for x in &mut c {
                            if x.speaker == n {
                                x.speaker = self.speaker.trim().into();
                            }
                        }
                        self.attempt(|s| s.apply(c));
                    }
                });
            }
        });
    }
    fn appearance(&mut self, u: &mut Ui) {
        u.label(bold("字幕外观（可选）", 19.));
        hint(
            u,
            "默认样式可以直接用。想换外观就选一个预设，画面会同步显示效果。",
        );
        check_box(
            u,
            &mut self.opts,
            "show_sample",
            "空白时段显示示例字幕",
            true,
        );
        let style = &mut self.opts["subtitle_style"];
        if !style.is_object() {
            *style = json!({});
        }
        ComboBox::from_id_salt("preset").width(u.available_width()).selected_text("选择样式预设…").show_ui(u,|u|{
            for (label,fg,tr,size,outline)in [("经典双语","#FFFFFF","#FFE0A3",30,2),("白字黑边","#FFFFFF","#FFFFFF",32,3),("醒目金黄","#FFE466","#FFFFFF",38,3),("清新蓝白","#B6EDFF","#FFFFFF",28,1)]{
                if u.selectable_label(false,label).clicked(){*style=json!({"color":fg,"translation_color":tr,"font_size":size,"translation_size":size,"outline":outline});}
            }
        });
        for (i, label) in ["字体、大小与颜色", "描边、阴影与底板", "位置与排版"]
            .iter()
            .enumerate()
        {
            if disclosure(u, label) {
                match i {
                    0 => {
                        field(u, style, "font_family", "Microsoft YaHei");
                        u.horizontal(|u| {
                            check_box(u, style, "bold", "粗体", true);
                            check_box(u, style, "italic", "斜体", false);
                            check_box(u, style, "underline", "下划线", false);
                        });
                        num(u, style, "font_size", "原文字号", 30., 8.0..=120., 1.);
                        num(
                            u,
                            style,
                            "translation_size",
                            "译文字号",
                            30.,
                            8.0..=120.,
                            1.,
                        );
                        color_picker(u, style, "color", "原文颜色");
                        color_picker(u, style, "translation_color", "译文颜色");
                    }
                    1 => {
                        num(u, style, "outline", "描边宽度", 2., 0.0..=12., 0.1);
                        color_picker(u, style, "outline_color", "描边颜色");
                        num(u, style, "shadow", "阴影距离", 2., 0.0..=20., 0.1);
                        color_picker(u, style, "shadow_color", "阴影颜色");
                        num(u, style, "opacity", "整体不透明度 %", 100., 0.0..=100., 1.);
                        num(
                            u,
                            style,
                            "background_opacity",
                            "底板不透明度 %",
                            0.,
                            0.0..=100.,
                            1.,
                        );
                        color_picker(u, style, "background_color", "底板颜色");
                        num(u, style, "padding", "底板内边距", 10., 0.0..=40., 1.);
                        num(u, style, "radius", "底板圆角", 8., 0.0..=40., 1.);
                    }
                    _ => {
                        num(u, style, "line_spacing", "行间距", 5., 0.0..=40., 1.);
                        u.horizontal(|u| {
                            for (t, y) in [("顶部", 15), ("居中", 55), ("底部", 95)] {
                                if u.button(t).clicked() {
                                    style["x"] = json!(50);
                                    style["y"] = json!(y);
                                }
                            }
                        });
                        num(u, style, "x", "水平中心 %", 50., 0.0..=100., 0.1);
                        num(u, style, "y", "底边 %", 95., 0.0..=100., 0.1);
                        num(u, style, "rotation", "旋转角度", 0., -180.0..=180., 1.);
                        num(u, style, "width", "最大行宽 %", 90., 10.0..=100., 1.);
                        choose(
                            u,
                            style,
                            "alignment",
                            "对齐",
                            &[("center", "居中"), ("left", "靠左"), ("right", "靠右")],
                        );
                    }
                }
            }
        }
        hint(
            u,
            "拖动画面中的字幕可移动位置。外观用于 ASS 和带字幕的视频，SRT / VTT 只保留文字与时间。",
        );
        if u.add_sized([u.available_width(), 32.], Button::new("恢复默认样式"))
            .clicked()
        {
            *style = json!({});
        }
        u.add_space(4.);
        if disclosure(u, "校对、重识别与说话人") {
            self.edit_panel(u);
        }
    }
    fn generation_panel(&mut self, u: &mut Ui) {
        u.label(bold("生成字幕", 19.));
        hint(u, "保留默认选项也能用。选好后点「开始生成字幕」。");
        title(u, "视频里说的是什么语言？");
        combo(
            u,
            &mut self.opts,
            "language",
            &[
                ("", "自动识别"),
                ("Japanese", "日语"),
                ("Chinese", "中文"),
                ("English", "英语"),
            ],
        );
        if self.opts["language"] == "Chinese" {
            self.mode = "original".into();
            hint(u, "中文视频会直接生成中文字幕，无需额外翻译。");
            self.opts["bilingual"] = json!(false);
        } else {
            title(u, "需要中文翻译吗？");
            let mut need = flag(&self.opts, "bilingual", false);
            let previous = need;
            ComboBox::from_id_salt("need")
                .width(u.available_width())
                .selected_text(if need {
                    "需要 · 原文和中文一起显示"
                } else {
                    "不需要 · 只识别原文"
                })
                .show_ui(u, |u| {
                    u.selectable_value(&mut need, true, "需要 · 原文和中文一起显示");
                    u.selectable_value(&mut need, false, "不需要 · 只识别原文");
                });
            if previous != need {
                self.mode = if need { "bilingual" } else { "original" }.into();
                self.opts["bilingual"] = json!(need);
            }
            if need {
                title(u, "翻译方式");
                combo(
                    u,
                    &mut self.opts,
                    "translation_backend",
                    &[
                        ("local", "在本机翻译 · 无需联网"),
                        ("online", "使用在线翻译服务"),
                    ],
                );
                if self.opts["translation_backend"] == "online" {
                    hint(u, "字幕文本和术语将发送到配置的在线服务。");
                    if u.add(quiet("设置翻译服务")).clicked() {
                        self.attempt(|s| s.switch(Page::Settings));
                    }
                }
                if disclosure(u, "术语与风格") {
                    for (k, h) in [
                        ("translation_glossary", "人名对照与术语"),
                        ("translation_prompt", "翻译风格要求"),
                    ] {
                        let mut t = text(&self.opts, k).to_owned();
                        if u.add(
                            TextEdit::multiline(&mut t)
                                .char_limit(6000)
                                .hint_text(h)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY),
                        )
                        .changed()
                        {
                            self.opts[k] = json!(t);
                        }
                    }
                }
            }
        }
        if disclosure(u, "高级设置") {
            hint(u, "识别方式");
            combo(
                u,
                &mut self.opts,
                "recognition_backend",
                &[
                    ("local", "本机识别 · Qwen3-ASR-1.7B（推荐）"),
                    ("online", "在线识别 · OpenAI 兼容接口"),
                ],
            );
            if self.opts["recognition_backend"] == "online"
                && u.add(quiet("设置识别服务")).clicked()
            {
                self.attempt(|s| s.switch(Page::Settings));
            }
            if self.player.info.tracks > 1 {
                let old = self.player.track;
                ComboBox::from_id_salt("tracks")
                    .width(u.available_width())
                    .selected_text(format!("第 {} 音轨", old + 1))
                    .show_ui(u, |u| {
                        for i in 0..self.player.info.tracks {
                            u.selectable_value(
                                &mut self.player.track,
                                i,
                                format!("第 {} 音轨", i + 1),
                            );
                        }
                    });
                if self.player.track != old {
                    self.player.pause();
                    self.opts["track"] = json!(self.player.track);
                    self.audio = None;
                    self.wave.clear();
                }
            }
            choose(
                u,
                &mut self.opts,
                "device",
                "运行设备",
                &[("auto", "自动使用 GPU"), ("cpu", "CPU 兼容")],
            );
            choose(
                u,
                &mut self.opts,
                "segmentation_mode",
                "字幕分段",
                &[("smart", "智能分割"), ("fixed", "限定字数")],
            );
            if text(&self.opts, "segmentation_mode") == "fixed" {
                num(
                    u,
                    &mut self.opts,
                    "max_chars",
                    "字符上限",
                    30.,
                    16.0..=100.,
                    1.,
                );
            }
            field(u, &mut self.opts, "context", "人名、地名、专业词汇（可选）");
        }
        if self.opts["recognition_backend"] == "online" {
            u.colored_label(WARN, "语音片段与提示词将发送到在线识别服务。");
        }
        u.add_space(4.);
        u.horizontal(|u| {
            hint(u, "功能准备情况");
            right(u, |u| {
                if u.add(quiet("管理模型")).clicked() {
                    self.attempt(|s| s.switch(Page::Settings));
                }
            });
        });
        let ready = self.root.join(".venv/Scripts/python.exe").is_file()
            && api::model_path(&self.root, &self.settings, "align_model")
                .join("config.json")
                .is_file()
            && (self.opts["recognition_backend"] == "online"
                || self.root.join("models/Qwen3-ASR-1.7B").is_dir());
        hint(
            u,
            if ready {
                "●  本机推理组件已安装"
            } else {
                "需要准备推理组件，请检查模型和运行环境"
            },
        );
        let incomplete = matches!(
            self.doc.as_ref().unwrap().status.as_str(),
            "recognizing" | "aligning"
        );
        if incomplete {
            if wide(u, "继续上次处理") {
                self.attempt(|s| s.start(Action::Generate(true, false)));
            }
            if text(&self.opts, "recognition_backend") == "online"
                && u.button("仅用本机补识别缺失片段").clicked()
            {
                self.attempt(|s| s.start(Action::Generate(true, true)));
            }
        }
        let has = !self.cues().is_empty();
        u.add_enabled_ui(self.doc.as_ref().unwrap().video.is_file(), |u| {
            if wide(
                u,
                if has || incomplete {
                    "重新生成字幕"
                } else {
                    "开始生成字幕"
                },
            ) {
                if has || incomplete {
                    self.dialog = Dialog::Regenerate;
                } else {
                    self.attempt(|s| s.start(Action::Generate(false, false)));
                }
            }
        });
        if has && u.button("使用对齐缓存重新分段").clicked() {
            self.attempt(|s| s.start(Action::Rebuild));
        }
    }
    pub fn inspector(&mut self, u: &mut Ui) {
        let original = self.opts.clone();
        let mode = self.mode.clone();
        match self.tab {
            0 => self.generation_panel(u),
            1 => {
                if self.draft.is_some() {
                    self.edit_panel(u)
                } else {
                    self.appearance(u)
                }
            }
            _ => {
                u.label(bold("保存成品", 19.));
                hint(u, "工程已自动保存。这里保存的是可以播放或分享的成品。");
                Frame::new()
                    .fill(Color32::from_rgb(255, 244, 238))
                    .inner_margin(10)
                    .corner_radius(7)
                    .show(u, |u| {
                        u.set_width(u.available_width());
                        hint(
                            u,
                            format!("共 {} 条字幕\n建议先检查文字和时间轴。", self.cues().len()),
                        );
                    });
                let label = match self.mode.as_str() {
                    "original" => "原文字幕",
                    "translated" => "中文字幕",
                    _ => "双语字幕",
                };
                title(u, format!("当前内容：{label}"));
                u.push_id("export", |u| mode_picker(u, &mut self.mode));
                u.add_space(5.);
                title(u, "字幕文件");
                hint(u,"适合在播放器或剪辑软件中加载，常用 SRT 格式。ASS 还支持字体、颜色、位置和描边。");
                if u.add_sized([u.available_width(), 32.], secondary("保存字幕文件…"))
                    .clicked()
                {
                    self.attempt(Self::save_dialog);
                }
                if self.player.info.video {
                    u.add_space(9.);
                    title(u, "带字幕的视频");
                    hint(u, "适合直接发给别人观看，字幕和画面一起保存为 MP4。");
                    if wide(u, "保存带字幕的视频…") {
                        self.attempt(Self::save_video);
                    }
                    if disclosure(u, "更多导出设置") {
                        video_opts(
                            u,
                            &mut self.opts["video_export"],
                            &self.player.info,
                            self.player.track,
                        );
                    }
                }
                if u.add_sized([u.available_width(), 32.], quiet("调整字幕样式 →"))
                    .clicked()
                {
                    self.tab = 1;
                }
                if u.add_sized(
                    [u.available_width(), 32.],
                    Button::new("打开工程导出文件夹"),
                )
                .clicked()
                {
                    let dir = self.doc.as_ref().unwrap().folder().join("exports");
                    let _ = fs::create_dir_all(&dir);
                    open_folder(&dir);
                }
            }
        }
        if original != self.opts || mode != self.mode {
            self.edited();
        }
    }
    pub fn save_video(&mut self) -> Result<()> {
        self.edited();
        self.flush()?;
        let p = self.doc.as_ref().unwrap();
        ensure!(
            !matches!(p.status.as_str(), "recognizing" | "aligning"),
            "时间轴尚未完成，请先继续处理"
        );
        ensure!(
            self.player.info.video && p.video.is_file(),
            "请先关联原视频"
        );
        ensure!(!p.cues.is_empty(), "请先生成或导入字幕");
        ensure!(
            self.mode == "original" || !p.cues.iter().any(Cue::pending),
            "请先补全翻译，或切换到原文字幕"
        );
        let dir = p.folder().join("exports");
        if let Some(path) = choose_target(&dir, &format!("{}-带字幕", name(&p.path)), "mp4") {
            ensure!(ext(&path) == "mp4", "请选择 MP4 文件");
            let export = Export {
                clip: false,
                target: path,
                start: 0.,
                end: self.player.info.duration,
                mode: self.mode.clone(),
                burn: true,
                sidecar: false,
                track: self.player.track,
            };
            self.start(Action::Export(export, p.video.clone()))?;
        }
        Ok(())
    }
    pub fn save_dialog(&mut self) -> Result<()> {
        self.edited();
        self.flush()?;
        let p = self.doc.as_ref().unwrap();
        ensure!(
            !matches!(p.status.as_str(), "recognizing" | "aligning"),
            "时间轴尚未完成，请先继续处理"
        );
        let dir = p.folder().join("exports");
        fs::create_dir_all(&dir)?;
        if let Some(mut f) = rfd::FileDialog::new()
            .set_title("保存字幕文件")
            .set_directory(dir)
            .set_file_name(format!("{}-{}", name(&p.path), self.mode))
            .add_filter("SubRip", &["srt"])
            .add_filter("WebVTT", &["vtt"])
            .add_filter("ASS 字幕", &["ass"])
            .save_file()
        {
            if f.extension().is_none() {
                f.set_extension("srt");
                ensure!(!f.exists(), "同名文件已存在，请另选文件名");
            }
            formats::export(p, &p.cues, &self.mode, &f)?;
            self.info(format!("已导出 {}", f.display()));
            self.last_output = Some(f);
            self.edited();
        }
        Ok(())
    }

    pub fn queue_ui(&mut self, u: &mut Ui) {
        u.add_space(8.);
        u.horizontal(|u| {
            title(u, "批量队列");
            tag(u, format!("{} 个文件", self.jobs.len()), false);
        });
        u.add_space(8.);
        u.columns(3,|panes|{
            let (a,b)=panes.split_at_mut(1);
            box_frame().show(&mut a[0],|u|{
                u.set_width(u.available_width());u.set_height(u.available_height()-16.);
                ScrollArea::vertical().show(u,|u|{
                    title(u,"队列设置");u.add_enabled_ui(!self.running&&!self.busy(),|u|{
                        generation(u,&mut self.queue_opts);
                        u.separator();u.label("自动导出");
                        u.horizontal(|u|{for k in ["srt","vtt","ass","mp4"]{u.selectable_value(&mut self.batch_format,k.into(),k.to_uppercase());}});
                        hint(u,"按顺序处理，每个文件独立建工程。成品保存在各工程的 exports 文件夹。纯音频选择 MP4 时会保存 SRT。");
                        if wide(u,"开始处理"){self.running=self.jobs.iter().any(|b|b.status=="等待");if !self.running{self.info("请先添加文件，或重新排入失败任务");}}
                    });
                    if self.running&&u.button("完成当前文件后暂停").clicked(){self.running=false;}
                });
            });
            let width=b[0].available_width()+b[1].available_width()-24.;
            box_frame().show(&mut b[0],|u|{
                u.set_width(width);u.set_height(u.available_height()-16.);
                u.horizontal(|u|{title(u,"文件列表");if u.button("添加文件").clicked(){self.enqueue(pick());}
                    if !self.busy()&&u.button("清除已完成").clicked(){self.jobs.retain(|b|b.status!="已完成");}
                });u.separator();
                if self.jobs.is_empty(){hint(u,"把多个音频或视频拖到窗口，即可加入队列。");}
                let mut open=None;let mut remove=None;let can_change=!self.busy()&&!self.running;
                ScrollArea::vertical().id_salt("queue").show(u,|u|{
                    for (i,b) in self.jobs.iter_mut().enumerate(){
                        u.horizontal(|u|{
                            u.label(format!("{:02}",i+1));u.add_sized([width-246.,26.],Label::new(name(&b.media)).truncate()).on_hover_text(b.media.display().to_string());
                            if can_change{
                                if let Some(path)=&b.project{if u.small_button("打开").clicked(){open=Some(path.clone());}}
                                if b.status.starts_with("失败")&&u.small_button("重试").clicked(){b.status="等待".into();}
                                if u.small_button("移除").clicked(){remove=Some(i);}
                            }
                        });u.colored_label(if b.status.starts_with("失败"){WARN}else{TEAL},&b.status);u.separator();
                    }
                });
                if let Some(i)=remove{self.jobs.remove(i);}
                if let Some(path)=open{self.attempt(|s|s.import(&path));}
            });
        });
    }
    pub fn settings_ui(&mut self, u: &mut Ui) {
        u.add_space(6.);
        u.horizontal(|u| {
            title(u, "服务设置");
            right(u, |u| {
                if primary(u, "保存设置") && !self.busy() {
                    self.attempt(|s| {
                        if s.root.join("settings.json").exists() {
                            ensure!(
                                read_json(&s.root.join("settings.json"))?.is_object(),
                                "原配置损坏，未覆盖"
                            );
                        }
                        let old = api::settings(&s.root)?;
                        api::save(&s.root, &mut s.settings, &mut s.keys)?;
                        for k in ["translation_backend", "recognition_backend"] {
                            if old[k] != s.settings[k] {
                                s.opts[k] = s.settings[k].clone();
                                s.queue_opts[k] = s.settings[k].clone();
                                s.edited();
                            }
                        }
                        if old["align_model"] != s.settings["align_model"] {
                            s.engine.release();
                        }
                        s.info("已保存设置，密钥已由当前 Windows 用户加密");
                        Ok(())
                    });
                }
            });
        });
        hint(u,"密钥绑定到接口地址。留空沿用同地址已保存的密钥。识别与翻译共用接口时，可只填写翻译密钥。");
        ScrollArea::vertical().show(u,|u|{
            u.add_enabled_ui(!self.busy(),|u|{
            u.horizontal_wrapped(|u|{
                choose(u,&mut self.settings,"recognition_backend","识别方式",&[("local","本机识别"),("online","在线识别")]);
            });
            choose(u,&mut self.settings,"translation_backend","翻译方式",&[("local","本机翻译"),("online","在线翻译")]);
            u.columns(2,|cols|{for (i,k) in [ASR,LLM].into_iter().enumerate(){
                box_frame().show(&mut cols[i],|u|{
                    u.set_width(u.available_width());u.push_id(k,|u|{
                        title(u,if i==0{"在线语音识别"}else{"翻译和 AI 校对"});
                        let v=&mut self.settings[k];
                        u.label("服务地址");field(u,v,"base_url","https://…/v1");
                        u.label("模型 ID");field(u,v,"model","模型名称");
                        let key_present=!text(&self.settings,&format!("{k}_secret")).is_empty();
                        u.label("API 密钥");
                        u.add(TextEdit::singleline(&mut self.keys[i]).password(true).hint_text(if key_present{"已保存 · 留空保留"}else{"输入密钥"}).desired_width(f32::INFINITY));
                        let v=&mut self.settings[k];
                        num(u,v,"timeout","超时（秒）",120.,5.0..=600.,1.);num(u,v,"concurrency","并发数",if i==0{4.}else{2.},1.0..=if i==0{8.}else{4.},1.);
                        num(u,v,"requests_per_minute","每分钟请求数，0 表示不限",if i==0{0.}else{60.},0.0..=600.,1.);
                        if i==1{
                            if u.button("填入 OpenAI 预设").on_hover_text("保留已输入的密钥，可修改模型 ID").clicked(){
                                *v=json!({"base_url":"https://api.openai.com/v1","model":"gpt-6.1-terra","response_format":"json_schema","token_parameter":"max_completion_tokens","max_tokens":8192,"reasoning_effort":"low","thinking_mode":"auto","batch_size":10,"concurrency":4,"requests_per_minute":120,"timeout":number(v,"timeout",120.)});
                            }
                            choose(u,v,"thinking_mode","思考模式",&[("auto","服务默认"),("enabled","开启"),("disabled","关闭")]);
                            choose(u,v,"token_parameter","输出上限参数",&[("auto","自动"),("max_tokens","max_tokens"),("max_completion_tokens","max_completion_tokens")]);
                            num(u,v,"batch_size","每批字幕条数",10.,1.0..=20.,1.);
                            num(u,v,"max_tokens","最大输出 Token",4096.,256.0..=32768.,1.);
                            choose(u,v,"response_format","JSON 输出方式",&[("auto","自动兼容"),("json_object","JSON Object"),("json_schema","JSON Schema"),("prompt","提示词")]);
                            choose(u,v,"reasoning_effort","推理强度",&[("default","服务默认"),("none","关闭"),("low","低"),("medium","中"),("high","高"),("xhigh","极高")]);
                        }else{
                            hint(u,"只发送语音片段及识别提示。时间轴和人声检测在本机完成。");
                        }
                        u.horizontal_wrapped(|u|{
                            if u.button(if i==0{"测试识别连接"}else{"测试翻译"}).clicked(){
                                self.attempt(|s|s.service(Some(k),vec![]));
                            }
                            if key_present && u.button("清除密钥").on_hover_text("保存设置后生效").clicked(){
                                self.keys[i].clear();
                                self.settings.as_object_mut().unwrap().remove(&format!("{k}_secret"));
                            }
                        });
                        hint(u,if i==0{"测试发送 1 秒静音，可能产生费用。"}else{"测试发送固定英文短句，可能产生费用。"});
                    });
                });
            }});
            box_frame().show(u,|u|{
                u.set_width(u.available_width());title(u,"费用估算");hint(u,"按同一货币单位填写单价，填 0 表示未知。语音按成功识别时长估算，文本按服务返回的 Token 估算，不含失败请求可能产生的费用。");
                let prices=&mut self.settings["rust_prices"];
                u.columns(3,|cols|{
                    num(&mut cols[0],prices,"per_minute","语音 / 分钟",0.,0.0..=100000.,0.001);
                    num(&mut cols[1],prices,"per_million_in","输入 / 百万 Token",0.,0.0..=1e6,0.01);
                    num(&mut cols[2],prices,"per_million_out","输出 / 百万 Token",0.,0.0..=1e6,0.01);
                });
            });
            box_frame().show(u,|u|{
                u.set_width(u.available_width());title(u,"本机模型");
                hint(u,"模型目录留空时使用默认路径。选择后请保存设置。");
                let mut missing=vec![];
                for (k,label,asset) in [("asr_model","语音识别","asr"),("align_model","时间对齐","align"),("translation_model","本机翻译","translate")]{
                    let path=api::model_path(&self.root,&self.settings,k);
                    let file=k=="translation_model";
                    let ready=if file{path.is_file()}else{path.join("config.json").is_file()};
                    if !ready && (k=="align_model"||k=="asr_model"&&self.settings["recognition_backend"]!="online"||file&&self.settings["translation_backend"]!="online"){missing.push(asset);}
                    u.push_id(k,|u|{u.horizontal_wrapped(|u|{
                        tag(u,format!("{label}  {}",if ready{"可用"}else{"缺失"}),!ready);
                        if k!="asr_model"{
                            if u.button(if file{"选择 GGUF…"}else{"选择目录…"}).clicked(){
                                let dlg=rfd::FileDialog::new().set_directory(self.root.join("models"));
                                if let Some(new)=if file{dlg.add_filter("GGUF",&["gguf"]).pick_file()}else{dlg.pick_folder()}{
                                    self.settings[k]=json!(new);
                                }
                            }
                            if u.button("默认路径").clicked(){self.settings[k]=json!("");}
                        }
                        hint(u,path.display().to_string());
                    });});
                }
                if self.settings["translation_backend"]!="online" && !self.root.join("runtime/llama-cuda/llama-server.exe").is_file(){missing.push("runtime");}
                if self.root.join("models/speaker.onnx").is_file(){tag(u,"说话人模型  可用",false);}
                else if u.button("下载说话人模型").clicked(){self.attempt(|s|s.service(None,vec!["speaker"]));}
                u.horizontal_wrapped(|u|{
                    if !missing.is_empty() && u.button(format!("下载缺少的默认组件（{}）",missing.join("、"))).on_hover_text("下载到默认目录，如需切换路径，请点击默认路径并保存").clicked(){
                        self.attempt(|s|s.service(None,missing));
                    }
                    if u.button("打开模型目录").clicked(){open_folder(&self.root.join("models"));}
                    if self.active.is_none() && self.engine.resident() && u.button("释放推理内存").clicked(){self.engine.release();}
                });
                hint(u,"模型按显存余量加载，空闲 3 分钟自动释放。首次使用可运行 setup-inference.cmd 安装推理环境。");
            });
            });
        });
    }

    fn clip_ui(&mut self, u: &mut Ui) {
        let total = self.player.info.duration;
        let video = self.player.info.video;
        let quick = self.temporary.is_some()
            && !self.preview
            && self.doc.as_ref().is_some_and(|d| {
                self.temporary
                    .as_ref()
                    .is_some_and(|t| d.path.starts_with(t.path()))
            });
        hint(
            u,
            format!("{}    ·    {}", name(&self.player.src), stamp(total)),
        );
        if video {
            if let Some(tx) = &self.player.texture {
                u.vertical_centered(|u| {
                    u.image((tx.id(), vec2(320., 180.)));
                });
            }
        }
        let (r, resp) =
            u.allocate_exact_size(vec2(u.available_width(), 58.), Sense::click_and_drag());
        let p = u.painter();
        p.rect_filled(r, 6, NIGHT);
        let x = |v: f64| r.left() + 12. + (r.width() - 24.) * (v / total.max(0.001)) as f32;
        let t = |x: f32| ((x - r.left() - 12.) / (r.width() - 24.)).clamp(0., 1.) as f64 * total;
        let (a, b) = (x(self.clip[0]), x(self.clip[1]));
        if let Some(strip) = &mut self.strip {
            strip.paint(u, r.shrink2(vec2(12., 2.)));
        }
        p.rect_filled(
            Rect::from_min_max(r.min, pos2(a, r.bottom())),
            0,
            Color32::from_black_alpha(145),
        );
        p.rect_filled(
            Rect::from_min_max(pos2(b, r.top()), r.max),
            0,
            Color32::from_black_alpha(145),
        );
        p.rect_stroke(
            Rect::from_min_max(pos2(a, r.top()), pos2(b, r.bottom())),
            1,
            Stroke::new(3_f32, Color32::from_rgb(255, 180, 91)),
            StrokeKind::Inside,
        );
        for c in self.cues() {
            p.hline(
                x(c.start)..=x(c.end),
                r.bottom() - 6.,
                Stroke::new(3_f32, MINT),
            );
        }
        for xx in [a - 5., b + 5.] {
            p.rect_filled(
                Rect::from_center_size(pos2(xx, r.center().y), vec2(10., 56.)),
                4,
                Color32::from_rgb(255, 180, 91),
            );
        }
        p.vline(x(self.player.at), r.y_range(), Stroke::new(2_f32, WHITE));
        if let Some(pt) = resp.interact_pointer_pos() {
            if resp.drag_started() {
                self.drag = Some(((pt.x - a).abs() < (pt.x - b).abs(), 0.));
                self.player.pause();
            }
            if let Some((left, _)) = self.drag {
                let v = sec(ms(t(pt.x)));
                if left {
                    self.clip[0] = v.min(self.clip[1] - 0.001).max(0.);
                } else {
                    self.clip[1] = v.max(self.clip[0] + 0.001).min(total);
                }
                if resp.drag_stopped() {
                    self.drag = None;
                    self.player.seek(v);
                }
            }
            if resp.clicked() {
                self.player.seek(t(pt.x));
            }
        }
        u.horizontal(|u| {
            for i in 0..2 {
                u.label(if i == 0 { "开始" } else { "结束" });
                let r = u.add(
                    DragValue::new(&mut self.clip[i])
                        .speed(0.01)
                        .range(0.0..=total)
                        .fixed_decimals(3)
                        .custom_formatter(|v, _| stamp(v))
                        .custom_parser(|v| parse_time(v).ok()),
                );
                if r.changed() {
                    self.player.seek(self.clip[i]);
                }
            }
            hint(u, format!("时长  {}", stamp(self.clip[1] - self.clip[0])));
        });
        u.horizontal(|u| {
            if u.button(if self.player.playing {
                "暂停"
            } else {
                "试听选区"
            })
            .clicked()
                || (!u.ctx().wants_keyboard_input()
                    && u.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space)))
            {
                if self.player.playing {
                    self.player.pause();
                } else {
                    self.player.at = self.clip[0];
                    let b = self.clip[1];
                    self.attempt(|s| s.player.play(b));
                }
            }
            if u.button("重置").clicked() {
                self.clip = [0., total];
            }
            if !self.selected.is_empty() {
                u.add(
                    DragValue::new(&mut self.pad)
                        .range(0.0..=120.)
                        .speed(0.05)
                        .prefix("前后各 ")
                        .suffix(" 秒"),
                );
                if u.button("按所选字幕定位").clicked() {
                    self.attempt(Self::clip_selection);
                }
            }
        });
        u.horizontal(|u| {
            for f in ["mp4", "m4a", "mp3", "wav", "flac"] {
                if (f == "mp4" && video) || (f != "mp4" && self.player.info.tracks > 0) {
                    u.selectable_value(&mut self.format, f.into(), f.to_uppercase());
                }
            }
        });
        if !self.cues().is_empty() {
            u.horizontal(|u| {
                if self.format == "mp4" {
                    u.checkbox(&mut self.burn, "烧录字幕");
                }
                u.checkbox(&mut self.sidecar, "同时保存相对时间 SRT");
                mode_picker(u, &mut self.mode);
            });
        }
        if self.player.info.tracks > 1 {
            u.add(
                DragValue::new(&mut self.player.track)
                    .range(0..=self.player.info.tracks - 1)
                    .prefix("音轨索引  "),
            );
        }
        if wide(u, "另存片段…") {
            self.attempt(|s| {
                let doc = s.doc.as_ref().unwrap();
                ensure!(s.clip[0] < s.clip[1], "结束时间必须晚于开始时间");
                let dir = if quick {
                    s.player.src.parent().unwrap().to_path_buf()
                } else {
                    doc.folder().join("exports")
                };
                let title = format!(
                    "{}_{}-{}",
                    name(&s.player.src),
                    ms(s.clip[0]),
                    ms(s.clip[1])
                );
                if let Some(target) = choose_target(&dir, &title, &s.format) {
                    ensure!(ext(&target) == s.format, "扩展名与选择的格式不匹配");
                    let e = Export {
                        clip: true,
                        target,
                        start: s.clip[0],
                        end: s.clip[1],
                        mode: s.mode.clone(),
                        burn: s.burn && s.format == "mp4",
                        sidecar: s.sidecar,
                        track: s.player.track,
                    };
                    s.start(Action::Export(e, s.player.src.clone()))?;
                    s.dialog = Dialog::Closed;
                }
                Ok(())
            });
        }
    }
    pub fn dialog_ui(&mut self, c: &Context) {
        let which = self.dialog.clone();
        let name_title = match which {
            Dialog::Diff => "检查修改",
            Dialog::Split => "拆分字幕",
            Dialog::Clip => "快速切片",
            Dialog::Replace => "查找替换",
            Dialog::History => "历史版本",
            Dialog::Cache => "工程缓存",
            Dialog::Regenerate => "重新生成字幕",
            Dialog::Trash => "移至回收站",
            Dialog::Relink => "重新关联原媒体",
            Dialog::Name => {
                if self.blank {
                    "新建空工程"
                } else if self.rename_project {
                    "重命名工程"
                } else {
                    "另存工程副本"
                }
            }
            _ => "",
        };
        let modal=Modal::new(Id::new(name_title)).frame(box_frame()).show(c,|u|{
            u.set_width(570.);
            u.horizontal(|u|{title(u,name_title);right(u,|u|if u.button("关闭").clicked(){self.dialog=Dialog::Closed;});});u.separator();
            match which{
                Dialog::Clip=>self.clip_ui(u),
                Dialog::Split=>{
                    let q=self.cues()[self.row].clone();
                    let n=q.text.chars().count();
                    hint(u,"拖动滑块或点击文字选择断点。拆分后需要重新翻译这两条。");
                    let mut original=q.text.clone();
                    let resp=TextEdit::singleline(&mut original).desired_width(f32::INFINITY).show(u);
                    if resp.response.clicked() {
                        if let Some(range)=resp.cursor_range {self.split_pos=range.primary.ccursor.index.clamp(1,n-1);}
                    }
                    u.add(Slider::new(&mut self.split_pos,1..=n-1).text("断点位置"));
                    u.horizontal(|u|{
                        u.label("断点时间");
                        u.add(DragValue::new(&mut self.split_at).speed(0.01).fixed_decimals(3).suffix(" 秒").range(q.start+0.05..=q.end-0.05));
                        hint(u,stamp(self.split_at));
                    });
                    let (a,b)=q.text.split_at(q.text.char_indices().nth(self.split_pos).unwrap().0);
                    u.label(a.trim());u.separator();u.label(b.trim());
                    if wide(u,"确认拆分"){self.attempt(Self::split);}
                }
                Dialog::Diff=>{
                    let change=Change::make(self.cues(),&self.pending);
                    if let Some(saved)=&self.historical {
                        let current=self.doc.as_ref().unwrap();
                        let count=|different:fn(&Cue,&Cue)->bool| current.cues.iter().zip(&saved.cues).filter(|(a,b)|different(a,b)).count();
                        u.label(format!("{} 条 → {} 条    文字变更 {}    时间变更 {}    校对标记变更 {}",current.cues.len(),saved.cues.len(),
                            count(|a,b|a.text!=b.text||a.translation!=b.translation||a.translation_error!=b.translation_error),
                            count(|a,b|a.start!=b.start||a.end!=b.end),count(|a,b|a.reviewed!=b.reviewed)));
                        hint(u,format!("工程设置{}    媒体路径{}    播放位置 {}",if saved.options==current.options{"相同"}else{"有变化"},if saved.video==current.video{"相同"}else{"有变化"},stamp(number(&saved.editor,"position_ms",0.)/1000.)));
                    } else {hint(u,format!("{} 条 → {} 条    ·    确认前不会更改工程，应用后可撤销",self.cues().len(),self.pending.len()));}
                    let n=change.old.len().max(change.new.len());
                    ScrollArea::vertical().max_height(385.).show_rows(u,68.,n,|u,rows|{
                        for j in rows{
                            u.columns(2,|cols|{for (k,v) in [&change.old,&change.new].iter().enumerate(){
                                if let Some(q)=v.get(j){
                                    let t=format!("{} – {}   {}  {}",stamp(q.start),stamp(q.end),q.speaker,if q.reviewed{"已校对"}else{""});
                                    hint(&mut cols[k],t);cols[k].add(Label::new(RichText::new(q.body("bilingual").replace('\n',"  /  ")).color(if k==0{DIM}else{TEAL})).truncate()).on_hover_text(q.body("bilingual"));
                                }
                            }});u.separator();
                        }
                    });
                    if self.historical.is_some(){
                        hint(u,"完整恢复会先备份当前工程。媒体和缓存只恢复引用。");
                        if wide(u,"恢复完整工程"){self.attempt(Self::restore_history);}
                        if self.cues()!=self.pending && u.button("仅恢复字幕，保留当前设置").clicked(){self.attempt(Self::confirm);}
                    }else if wide(u,"应用修改并保存历史版本"){self.attempt(Self::confirm);}
                }
                Dialog::Replace=>{
                    u.add(TextEdit::singleline(&mut self.replace[0]).hint_text("查找文字或正则表达式").desired_width(f32::INFINITY));
                    u.add(TextEdit::singleline(&mut self.replace[1]).hint_text("替换为，正则捕获组用 $1").desired_width(f32::INFINITY));
                    u.horizontal(|u|{u.checkbox(&mut self.regex,"正则表达式");u.checkbox(&mut self.translated,"替换译文");u.checkbox(&mut self.selection_only,"仅所选条目");});
                    hint(u,"修改原文会清除对应译文和校对标记。");
                    if wide(u,"预览替换"){self.attempt(|s|{
                        s.finish_draft()?;let ids=if s.selection_only{s.rows()}else{(0..s.cues().len()).collect()};
                        let v=replacements(s.cues(),&ids,&s.replace[0],&s.replace[1],s.regex,s.translated)?;
                        s.propose(v)
                    });}
                }
                Dialog::History=>{
                    if self.versions.is_empty(){hint(u,"尚无历史版本");}
                    let mut load=None;
                    ScrollArea::vertical().max_height(350.).show(u,|u|{for path in &self.versions{
                        if let Ok(meta)=read_json(&path.with_extension("json")){
                            let t=chrono::DateTime::from_timestamp(number(&meta,"created",0.) as i64,0).unwrap_or_default().with_timezone(&chrono::Local);
                            u.horizontal(|u|{u.label(format!("{}    {}    {} 条",t.format("%Y-%m-%d %H:%M:%S"),text(&meta,"reason"),meta["cue_count"]));
                                right(u,|u|{if u.button("比较与恢复").clicked(){load=Some(path.clone());}});});
                        }
                    }});
                    hint(u,"可恢复完整工程，也可仅恢复字幕。");
                    if let Some(path)=load{self.attempt(|s|s.compare_history(&path));}
                }
                Dialog::Cache=>{
                    if self.cache_files.is_empty(){hint(u,"当前工程没有缓存。");}
                    let active=self.doc.as_ref().unwrap().cache();let folder=self.doc.as_ref().unwrap().folder();
                    ScrollArea::vertical().max_height(285.).show(u,|u|{
                        for (i,(dir,b))in self.cache_files.iter().enumerate(){
                            u.radio_value(&mut self.cache_index,i,format!("{}    {:.1} MB  {}",dir.strip_prefix(folder).unwrap_or(dir).display(),*b as f64/1048576.,if dir==&active{"当前识别缓存"}else{""}));
                        }
                    });
                    hint(u,"旧缓存可移出工程，仍在 projects/.trash-cache 中占用空间。确认不再需要后，可在文件夹中删除。");
                    u.horizontal(|u|{
                        if u.button("移出所选旧缓存").clicked(){self.attempt(Self::archive_cache);}
                        if u.button("打开缓存回收目录").clicked(){let path=self.root.join("projects/.trash-cache");let _=fs::create_dir_all(&path);open_folder(&path);}
                    });
                }
                Dialog::Regenerate=>{
                    u.label("重新生成会从头处理，开始前自动保存历史版本。");
                    if self.opts["recognition_backend"]=="online"{u.colored_label(WARN,"重新发送语音可能重复计费。已有进度时可选择继续上次处理。");}
                    if primary(u,"保存版本并重新生成"){self.attempt(|s|s.start(Action::Generate(false,false)));self.dialog=Dialog::Closed;}
                }
                Dialog::Trash=>{
                    u.label(format!("移除「{}」及其工程目录？原媒体留在原处，稍后可从回收站恢复。",name(&self.target)));
                    if primary(u,"移至回收站"){self.attempt(|s|{
                        if s.doc.as_ref().is_some_and(|d|d.path==s.target){s.flush()?;s.doc=None;s.player=Player::new(&s.root);s.audio=None;}
                        trash(&s.root,&s.target,false)?;s.dialog=Dialog::Closed;s.refresh();Ok(())
                    });}
                }
                Dialog::Relink=>{
                    u.label(self.target.display().to_string());hint(u,"保留当前字幕。原缓存与新媒体不匹配时会禁用。");
                    if primary(u,"使用所选媒体"){self.attempt(|s|{
                        s.flush()?;let mut d=s.doc.clone().unwrap();d.snapshot("重新关联前")?;d.video=s.target.clone();d.extra.remove("video_relative");d.save()?;s.open(d)
                    });}
                }
                Dialog::Name=>{
                    u.text_edit_singleline(&mut self.rename);
                    if primary(u,"确定"){self.attempt(|s|{
                        s.flush()?;ensure!(!s.rename.trim().is_empty(),"请填写名称");
                        if s.rename_project{
                            let mut d=Doc::load(&s.target)?;
                            let new=s.target.with_file_name(format!("{}.yingziproj",safe(&s.rename)));
                            ensure!(!new.exists()||new==s.target,"同名文件已存在");
                            if new!=s.target{
                                let hist=d.versions().first().and_then(|p|p.parent().map(|p|p.to_owned()));
                                fs::rename(&s.target,&new)?;d.path=new.clone();
                                if let Some(hist)=hist{
                                    use sha2::{Digest,Sha256};
                                    let hash=format!("{:x}",Sha256::digest(new.file_name().unwrap().to_string_lossy().as_bytes()));
                                    let newhist=hist.with_file_name(&hash[..16]);
                                    if let Err(e)=fs::rename(hist,newhist){fs::rename(&new,&s.target)?;return Err(e.into())}
                                }
                                if let Some(current)=s.doc.as_mut().filter(|cur|cur.path==s.target){current.path=new.clone();}
                                let meta=new.parent().unwrap().join(".project-meta.json");
                                let mut data=read_json(&meta).unwrap_or(json!({}));data["name"]=json!(safe(&s.rename));write_json(&meta,&data)?;
                            }
                            s.refresh();s.dialog=Dialog::Closed;return Ok(())
                        }
                        let next=if s.blank{
                            let mut d=Doc::create(&s.root,std::path::Path::new(""),s.opts.clone())?;
                            let path=d.path.with_file_name(format!("{}.yingziproj",safe(&s.rename)));fs::rename(&d.path,&path)?;d.path=path;d
                        }else{s.doc.as_ref().unwrap().clone_to(&s.root,&s.rename)?};s.open(next)
                    });}
                }

                _=>{}
            }
            if self.error{u.colored_label(WARN,&self.message);}
        });
        if modal.should_close() && self.dialog == which {
            self.dialog = Dialog::Closed;
        }
        if self.dialog == Dialog::Closed && which == Dialog::Clip {
            self.player.pause();
            self.drag = None;
            self.strip = None;
            if let Some(doc) = &self.doc {
                self.player.track =
                    crate::pipeline::track(doc).min(self.player.info.tracks.saturating_sub(1));
            }
        }
    }
}
