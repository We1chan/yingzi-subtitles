#![cfg_attr(not(test), windows_subsystem = "windows")]
mod api;
mod assets;
mod demo;
mod doc;
mod formats;
mod inference;
mod maintenance;
mod media;
mod panels;
mod pipeline;
mod strip;
mod studio;
#[cfg(test)]
mod tests;
mod timeline;
mod ui;
use anyhow::Result;
use eframe::egui::{self, *};
use std::{fs, path::PathBuf};
use studio::Studio;

fn fonts(ctx: &Context) {
    ctx.set_theme(Theme::Light);
    let mut defs = FontDefinitions::default();
    for (key, file) in [
        ("yahei", "msyh.ttc"),
        ("bold", "msyhbd.ttc"),
        ("japanese", "YuGothM.ttc"),
        ("symbols", "seguisym.ttf"),
    ] {
        if let Ok(bytes) = fs::read(
            PathBuf::from(std::env::var_os("WINDIR").unwrap_or("C:\\Windows".into()))
                .join("Fonts")
                .join(file),
        ) {
            defs.font_data
                .insert(key.into(), FontData::from_owned(bytes).into());
            if key == "bold" {
                defs.families.insert(
                    FontFamily::Name("heavy".into()),
                    vec!["bold".into(), "yahei".into()],
                );
            } else {
                for family in [FontFamily::Proportional, FontFamily::Monospace] {
                    let f = defs.families.get_mut(&family).unwrap();
                    if key == "yahei" {
                        f.insert(0, key.into());
                    } else {
                        f.push(key.into());
                    }
                }
            }
        }
    }
    ctx.set_fonts(defs);
    let mut style = (*ctx.style()).clone();
    style.visuals = Visuals::light();
    style.visuals.override_text_color = Some(ui::INK);
    style.visuals.panel_fill = ui::BG;
    style.visuals.window_fill = Color32::WHITE;
    style.visuals.extreme_bg_color = Color32::from_rgb(252, 251, 250);
    style.visuals.selection.bg_fill = ui::TINT;
    style.visuals.selection.stroke = Stroke::new(1_f32, ui::TEAL);
    style.visuals.widgets.inactive.weak_bg_fill = Color32::WHITE;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1_f32, Color32::from_rgb(223, 218, 213));
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1_f32, ui::ACCENT);
    style.visuals.widgets.hovered.weak_bg_fill = ui::TINT;
    style.visuals.widgets.inactive.corner_radius = 6.into();
    style.visuals.widgets.hovered.corner_radius = 6.into();
    style.spacing.item_spacing = vec2(8., 8.);
    style.spacing.button_padding = vec2(11., 6.);
    style.spacing.interact_size.y = 32.;
    style.spacing.combo_width = 100.;
    style.spacing.slider_width = 130.;
    for (k, n) in [
        (TextStyle::Body, 13.),
        (TextStyle::Button, 13.),
        (TextStyle::Heading, 21.),
        (TextStyle::Small, 12.),
        (TextStyle::Monospace, 13.),
    ] {
        style.text_styles.insert(k, FontId::proportional(n));
    }
    ctx.set_style(style);
}
fn root() -> Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let parent = exe.parent().unwrap();
    if parent.parent().is_some_and(|d| d.ends_with("target")) {
        return Ok(parent.parent().unwrap().parent().unwrap().into());
    }
    Ok(parent.into())
}
fn run() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let mut root = root()?;
    let preview = args.first().is_some_and(|s| s == "--preview");
    anyhow::ensure!(!preview || args.len() >= 2, "请指定截图输出路径");
    let mut temp = None;
    if preview {
        let tmp = tempfile::tempdir()?;
        root = tmp.path().to_path_buf();
        temp = Some(tmp);
    }
    fs::create_dir_all(root.join("projects"))?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("projects/.rust.lock"))?;
    let inbox = root.join("projects/.open");
    fs::create_dir_all(&inbox)?;
    if let Err(e) = fs2::FileExt::try_lock_exclusive(&lock) {
        if maintenance::is_command(&args) {
            anyhow::bail!("请先关闭映字再运行工程维护命令");
        }
        if e.raw_os_error() != fs2::lock_contended_error().raw_os_error() {
            return Err(e.into());
        }
        let paths = args
            .iter()
            .map(std::path::absolute)
            .collect::<std::io::Result<Vec<_>>>()?;
        doc::write_json(&inbox.join(format!("{}.json", doc::id())), &paths)?;
        return Ok(());
    }
    if maintenance::is_command(&args) {
        return maintenance::run(&root, &args);
    }
    let mut s = Studio::new(root);
    if preview {
        s.temporary = temp;
        demo::prepare(
            &mut s,
            args.get(2).and_then(|s| s.to_str()).unwrap_or("editor"),
        )?;
        s.screenshot = Some((PathBuf::from(args.get(1).unwrap()), 0));
    } else if !args.is_empty() {
        let paths = args
            .iter()
            .map(std::path::absolute)
            .collect::<std::io::Result<Vec<_>>>()?;
        if paths.len() == 1 {
            if let Err(e) = s.import(&paths[0]) {
                s.fail(e)
            }
        } else {
            s.enqueue(paths)
        }
    }
    let icon = image::load_from_memory_with_format(
        include_bytes!("../docs/yingzi.ico"),
        image::ImageFormat::Ico,
    )?
    .into_rgba8();
    let small = args.get(3).is_some_and(|s| s == "small");
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size(if small { [1100., 760.] } else { [1440., 940.] })
            .with_min_inner_size([1080., 720.])
            .with_icon(egui::IconData {
                width: icon.width(),
                height: icon.height(),
                rgba: icon.into_raw(),
            }),
        ..Default::default()
    };
    eframe::run_native(
        "映字 · 字幕工作台",
        options,
        Box::new(move |cc| {
            fonts(&cc.egui_ctx);
            Ok(Box::new(s))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
fn main() {
    if let Err(err) = run() {
        let _ = fs::write(
            std::env::temp_dir().join("yingzi-startup.log"),
            format!("{err:#}"),
        );
        if !std::env::args_os().any(|s| s == "--preview")
            && !maintenance::is_command(&std::env::args_os().skip(1).collect::<Vec<_>>())
        {
            rfd::MessageDialog::new()
                .set_title("映字")
                .set_description(format!("{err:#}"))
                .show();
        }
        std::process::exit(1);
    }
}
