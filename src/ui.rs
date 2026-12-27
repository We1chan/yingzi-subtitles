use crate::{doc::*, media::*, studio::*};
use anyhow::Result;
use eframe::egui::{self, *};
use std::{
    path::{Path, PathBuf},
    sync::atomic::Ordering,
    time::Duration,
};

pub const INK: Color32 = Color32::from_rgb(48, 45, 43);
pub const ACCENT: Color32 = Color32::from_rgb(255, 85, 34);
pub const TEAL: Color32 = Color32::from_rgb(163, 55, 19);
pub const TINT: Color32 = Color32::from_rgb(255, 232, 220);
pub const BG: Color32 = Color32::from_rgb(245, 244, 242);
pub const DIM: Color32 = Color32::from_rgb(129, 122, 116);
pub const LINE: Color32 = Color32::from_rgb(230, 226, 221);
pub const WARN: Color32 = Color32::from_rgb(177, 77, 37);
pub const NIGHT: Color32 = Color32::from_rgb(36, 37, 38);
pub const MINT: Color32 = Color32::from_rgb(255, 128, 87);
pub const WHITE: Color32 = Color32::WHITE;
pub fn heavy(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("heavy".into()))
}
pub fn bold(s: impl Into<String>, size: f32) -> RichText {
    RichText::new(s).font(heavy(size)).color(INK)
}
pub fn box_frame() -> Frame {
    Frame::new()
        .fill(WHITE)
        .corner_radius(10)
        .inner_margin(12)
        .stroke(Stroke::new(1_f32, LINE))
}
pub fn primary_btn(label: &str) -> Button<'_> {
    Button::new(bold(label, 13.).color(Color32::from_rgb(57, 23, 13)))
        .fill(ACCENT)
        .stroke(Stroke::NONE)
        .min_size(vec2(0., 38.))
        .corner_radius(6)
}
pub fn primary(ui: &mut Ui, label: &str) -> bool {
    ui.add(primary_btn(label)).clicked()
}
pub fn secondary(label: &str) -> Button<'_> {
    Button::new(bold(label, 13.).color(TEAL))
        .fill(Color32::from_rgb(255, 240, 232))
        .stroke(Stroke::new(1_f32, Color32::from_rgb(255, 211, 191)))
        .corner_radius(6)
}
pub fn quiet(label: &str) -> Button<'_> {
    Button::new(RichText::new(label).color(Color32::from_rgb(117, 106, 98))).frame(false)
}
pub fn wide(ui: &mut Ui, label: &str) -> bool {
    ui.add_sized([ui.available_width(), 38.], primary_btn(label))
        .clicked()
}
pub fn hint(ui: &mut Ui, s: impl Into<String>) {
    ui.label(RichText::new(s).size(12.).color(DIM));
}
pub fn title(ui: &mut Ui, s: impl Into<String>) {
    ui.label(bold(s, 15.));
}
pub fn tag(ui: &mut Ui, s: impl Into<String>, warn: bool) {
    let label = if warn {
        Color32::from_rgb(138, 75, 15)
    } else {
        Color32::from_rgb(62, 106, 72)
    };
    ui.add(
        Button::new(RichText::new(s).color(label).size(11.))
            .fill(if warn {
                Color32::from_rgb(255, 241, 220)
            } else {
                Color32::from_rgb(238, 245, 239)
            })
            .corner_radius(6)
            .stroke(Stroke::NONE)
            .sense(Sense::hover()),
    );
}
pub fn step(label: &str, active: bool) -> Button<'_> {
    if active {
        Button::new(bold(label, 13.).color(TEAL))
            .fill(TINT)
            .stroke(Stroke::new(1_f32, Color32::from_rgb(255, 213, 191)))
    } else {
        Button::new(RichText::new(label).color(Color32::from_rgb(140, 129, 120))).frame(false)
    }
}
pub fn right(ui: &mut Ui, f: impl FnOnce(&mut Ui)) {
    ui.with_layout(Layout::right_to_left(Align::Center), f);
}
pub fn open_folder(p: &Path) {
    let _ = cmd("explorer.exe").arg(p).spawn();
}
pub fn pick() -> Vec<PathBuf> {
    rfd::FileDialog::new()
        .add_filter(
            "音视频与映字工程",
            &[
                "mp4",
                "mov",
                "avi",
                "mkv",
                "webm",
                "flv",
                "mpg",
                "m4v",
                "ts",
                "mp3",
                "m4a",
                "aac",
                "wav",
                "flac",
                "opus",
                "ogg",
                "wma",
                "wmv",
                "mpeg",
                "mts",
                "m2ts",
                "ogv",
                "3gp",
                "3g2",
                "mka",
                "aif",
                "aiff",
                "yingziproj",
                "srt",
            ],
        )
        .add_filter("全部文件", &["*"])
        .pick_files()
        .unwrap_or_default()
}
pub fn choose_target(folder: &Path, label: &str, kind: &str) -> Option<PathBuf> {
    let _ = std::fs::create_dir_all(folder);
    let mut file = rfd::FileDialog::new()
        .set_directory(folder)
        .set_file_name(format!("{label}.{kind}"))
        .add_filter(kind.to_uppercase(), &[kind])
        .save_file()?;
    if file.extension().is_none() {
        file.set_extension(kind);
    }
    Some(file)
}
pub fn logo(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(40., 40.), Sense::hover());
    ui.painter().rect_filled(r, 9, ACCENT);
    ui.painter().text(
        r.center(),
        Align2::CENTER_CENTER,
        "字",
        heavy(23.),
        Color32::from_rgb(57, 23, 13),
    );
    ui.label(bold("映字", 23.));
    ui.add_space(15.);
}
impl Studio {
    pub fn attempt(&mut self, f: impl FnOnce(&mut Self) -> Result<()>) {
        if let Err(e) = f(self) {
            self.fail(e);
        }
    }
    fn input_paths(&mut self, paths: Vec<PathBuf>) {
        if self.busy() {
            self.fail("请先结束当前任务");
            return;
        }
        if paths.len() > 1 || self.page == Page::Queue {
            self.enqueue(paths);
        } else if let Some(p) = paths.first() {
            self.attempt(|s| s.import(p));
        }
    }
    fn keyboard(&mut self, c: &Context) {
        if self.dialog != Dialog::Closed {
            return;
        }
        let key = |m, k| c.input_mut(|i| i.consume_key(m, k));
        if !self.busy() {
            if key(Modifiers::CTRL | Modifiers::SHIFT, Key::O) {
                if let Some(p) = rfd::FileDialog::new()
                    .add_filter("映字工程", &["yingziproj"])
                    .pick_file()
                {
                    self.attempt(|s| s.import(&p));
                }
                return;
            }
            let new = key(Modifiers::CTRL, Key::N);
            if new || self.page == Page::Editor && key(Modifiers::CTRL | Modifiers::SHIFT, Key::S) {
                self.attempt(|s| {
                    s.flush()?;
                    s.blank = new;
                    s.rename_project = false;
                    s.rename = if new {
                        "未命名工程".into()
                    } else {
                        format!("{} 副本", name(&s.doc.as_ref().unwrap().path))
                    };
                    s.dialog = Dialog::Name;
                    Ok(())
                });
                return;
            }
        }
        if self.page == Page::Editor && !self.busy() {
            if key(Modifiers::CTRL, Key::S) {
                self.attempt(|s| {
                    s.edited();
                    s.flush()?;
                    s.info("工程已保存");
                    Ok(())
                });
                return;
            }
            if key(Modifiers::CTRL, Key::Enter) {
                self.attempt(|s| s.review(true));
                return;
            }
        }
        if c.wants_keyboard_input() {
            return;
        }
        if key(Modifiers::CTRL, Key::O) {
            self.input_paths(pick());
        }
        if self.page != Page::Editor {
            return;
        }
        if key(Modifiers::NONE, Key::Space) {
            self.attempt(Self::toggle);
        }
        if key(Modifiers::CTRL, Key::F) {
            self.show_search = true;
        }
        if key(Modifiers::ALT, Key::ArrowUp) {
            self.navigate(false);
        }
        if key(Modifiers::ALT, Key::ArrowDown) {
            self.navigate(true);
        }
        if key(Modifiers::ALT, Key::ArrowLeft) {
            self.player.seek(self.player.at - 2.);
        }
        if key(Modifiers::ALT, Key::ArrowRight) {
            self.player.seek(self.player.at + 2.);
        }
        if self.busy() {
            return;
        }
        if key(Modifiers::CTRL, Key::Z) {
            self.undo(false);
        }
        if key(Modifiers::CTRL, Key::Y) {
            self.undo(true);
        }
        if key(Modifiers::CTRL, Key::H) {
            self.attempt(|s| {
                s.finish_draft()?;
                s.dialog = Dialog::Replace;
                Ok(())
            });
        }
    }
    fn chrome(&mut self, c: &Context) {
        if self.page == Page::Home {
            SidePanel::left("sidebar")
                .show_separator_line(false)
                .exact_width(210.)
                .resizable(false)
                .frame(
                    Frame::new()
                        .fill(WHITE)
                        .inner_margin(Margin::symmetric(22, 26))
                        .stroke(Stroke::new(1_f32, LINE)),
                )
                .show(c, |u| {
                    u.spacing_mut().item_spacing.y = 12.;
                    u.label(bold("映字", 23.));
                    hint(u, "给视频加字幕");
                    u.add_space(20.);
                    if u.add_sized([166., 32.], Button::new("新建空工程"))
                        .clicked()
                    {
                        self.blank = true;
                        self.rename_project = false;
                        self.rename = "未命名工程".into();
                        self.dialog = Dialog::Name;
                    }
                    if u.add_sized([166., 32.], Button::new("导入工程…")).clicked() {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter("映字工程", &["yingziproj"])
                            .pick_file()
                        {
                            self.input_paths(vec![p]);
                        }
                    }
                    u.add_space(18.);
                    for (trash, label) in [(false, "所有工程"), (true, "回收站")] {
                        if u.add_sized([166., 34.], step(label, self.trash == trash))
                            .clicked()
                        {
                            self.trash = trash;
                            self.refresh();
                        }
                    }
                    u.separator();
                    for (label, page) in [("批量队列", Page::Queue), ("服务设置", Page::Settings)]
                    {
                        if u.add_sized([166., 34.], quiet(label)).clicked() {
                            self.attempt(|s| s.switch(page));
                        }
                    }
                    u.with_layout(Layout::bottom_up(Align::Center), |u| {
                        hint(u, "保存在本机 · 随时继续编辑");
                        if u.add(quiet("打开工程文件夹")).clicked() {
                            open_folder(&self.root.join("projects"));
                        }
                        if self.doc.is_some() && u.add(quiet("返回正在编辑的工程 →")).clicked()
                        {
                            self.page = Page::Editor;
                        }
                    });
                });
            return;
        }
        TopBottomPanel::top("top")
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(WHITE)
                    .inner_margin(Margin::symmetric(22, 12)),
            )
            .show(c, |u| {
                u.horizontal(|u| {
                    u.set_height(40.);
                    u.spacing_mut().item_spacing.x = 12.;
                    logo(u);
                    if self.page == Page::Editor {
                        let d = self.doc.as_ref().unwrap();
                        u.allocate_ui_with_layout(
                            vec2((u.available_width() - 540.).max(100.), 39.),
                            Layout::top_down(Align::Min),
                            |u| {
                                u.spacing_mut().item_spacing.y = 3.;
                                u.label(
                                    bold("双语字幕工作台", 10.)
                                        .color(Color32::from_rgb(155, 141, 131)),
                                );
                                u.add(Label::new(bold(name(&d.path), 13.)).truncate())
                                    .on_hover_text(d.path.display().to_string());
                            },
                        );
                        right(u, |u| {
                            u.add_enabled_ui(!self.busy(), |u| {
                                u.menu_button("更多", |u| self.more(u));
                                if u.add(secondary("选择视频")).clicked() {
                                    self.input_paths(pick());
                                }
                                if u.button("保存进度").clicked() {
                                    self.attempt(|s| {
                                        if s.draft.is_some() {
                                            s.commit()?;
                                        }
                                        s.edited();
                                        s.flush()?;
                                        s.info("工程已保存");
                                        Ok(())
                                    });
                                }
                                if u.button("工程库").clicked() {
                                    self.attempt(|s| s.switch(Page::Home));
                                }
                            });
                            let ar = text(&self.opts, "recognition_backend") == "online";
                            let tr = text(&self.opts, "translation_backend") == "online"
                                && flag(&self.opts, "bilingual", false);
                            tag(
                                u,
                                match (ar, tr) {
                                    (true, true) => "●  在线识别与翻译",
                                    (true, _) => "●  在线语音识别",
                                    (_, true) => "●  在线翻译",
                                    _ => "●  完全本地处理",
                                },
                                ar || tr,
                            );
                        });
                    } else {
                        for (label, page) in [
                            ("工程库", Page::Home),
                            ("工作台", Page::Editor),
                            ("批量队列", Page::Queue),
                            ("服务设置", Page::Settings),
                        ] {
                            if page == Page::Editor && self.doc.is_none() {
                                continue;
                            }
                            if u.add(step(label, page == self.page)).clicked() {
                                self.attempt(|s| s.switch(page));
                            }
                        }
                    }
                });
            });
        TopBottomPanel::bottom("status")
            .show_separator_line(false)
            .frame(
                box_frame()
                    .inner_margin(Margin::symmetric(12, 7))
                    .outer_margin(Margin {
                        left: 20,
                        right: 20,
                        top: 0,
                        bottom: 14,
                    }),
            )
            .show(c, |u| {
                u.horizontal(|u| {
                    if let Some(a) = &self.active {
                        u.add(
                            ProgressBar::new(a.progress)
                                .desired_width(145.)
                                .fill(TEAL)
                                .show_percentage(),
                        );
                        u.label(&a.message);
                        let t = a.since.elapsed().as_secs_f32();
                        hint(
                            u,
                            if a.progress > 0.03 {
                                format!(
                                    "{t:.0}s  ·  预计剩余 {:.0}s",
                                    a.stage.elapsed().as_secs_f32() * (1. - a.progress)
                                        / a.progress
                                )
                            } else {
                                format!("{t:.0}s")
                            },
                        );
                        right(u, |u| {
                            if u.button("取消").clicked() {
                                a.stop.store(true, Ordering::Relaxed);
                                self.running = false;
                            }
                            let usage = a.usage.lock().unwrap();
                            if usage.calls > 0 {
                                hint(u, usage.label());
                            }
                        });
                    } else {
                        let w = (u.available_width()
                            - if self.last_usage.calls > 0 {
                                485.
                            } else {
                                165.
                            })
                        .max(150.);
                        u.allocate_ui_with_layout(
                            vec2(w, 24.),
                            Layout::left_to_right(Align::Center),
                            |u| {
                                u.add(
                                    Label::new(
                                        RichText::new(&self.message)
                                            .size(13.)
                                            .color(if self.error { WARN } else { DIM }),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&self.message);
                            },
                        );
                        right(u, |u| {
                            u.menu_button("日志", |u| {
                                u.set_width(410.);
                                ScrollArea::vertical().max_height(200.).show(u, |u| {
                                    for line in self.log.iter().rev() {
                                        u.label(line);
                                    }
                                });
                            });
                            if let Some(p) = &self.last_output {
                                if u.small_button("打开目录").clicked() {
                                    open_folder(p.parent().unwrap());
                                }
                            }
                            if self.last_usage.calls > 0 {
                                hint(u, self.last_usage.label());
                            } else if self.page == Page::Editor {
                                hint(
                                    u,
                                    if self.dirty.is_some() || self.save_task.is_some() {
                                        "保存中…"
                                    } else {
                                        ""
                                    },
                                );
                            }
                        });
                    }
                });
            });
    }
    fn home(&mut self, u: &mut Ui) {
        if let Some(rx) = &self.cover_rx {
            loop {
                match rx.try_recv() {
                    Ok((p, img)) => {
                        self.covers.insert(
                            p,
                            u.ctx().load_texture("cover", img, TextureOptions::LINEAR),
                        );
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                        u.ctx().request_repaint_after(Duration::from_millis(80));
                        break;
                    }
                    Err(_) => {
                        self.cover_rx = None;
                        break;
                    }
                }
            }
        }
        u.spacing_mut().item_spacing.y = 18.;
        u.label(bold(
            if self.trash {
                "回收站"
            } else {
                "你的工程"
            },
            30.,
        ));
        hint(
            u,
            if self.trash {
                "保留工程、历史和缓存，恢复后可继续编辑。"
            } else {
                "从上次停下的地方继续，或开始一个新工程。"
            },
        );
        if !self.trash {
            box_frame()
                .inner_margin(Margin::symmetric(20, 16))
                .show(u, |u| {
                    u.set_width(u.available_width());
                    u.spacing_mut().item_spacing.y = 10.;
                    u.horizontal(|u| {
                        u.label(bold("第一次使用？从这里开始", 19.));
                        right(u, |u| {
                            if primary(u, "选择视频或音频 →") {
                                self.input_paths(pick());
                            }
                            if u.add(secondary("快速切片")).clicked() {
                                self.quick_clip();
                            }
                        });
                    });
                    hint(
                        u,
                        "① 选视频或音频     →     ② 自动生成字幕     →     ③ 检查并保存成品",
                    );
                    hint(
                        u,
                        "工程会自动命名、自动保存；关掉窗口后，下次从下面的列表继续。",
                    );
                });
        }
        u.horizontal(|u| {
            u.spacing_mut().item_spacing.x = 15.;
            let r = u.add(
                TextEdit::singleline(&mut self.search)
                    .hint_text("搜索工程名称或媒体…   Ctrl+F")
                    .desired_width(u.available_width() - 380.)
                    .margin(Margin::symmetric(10, 7)),
            );
            if u.input(|i| i.modifiers.ctrl && i.key_pressed(Key::F)) {
                r.request_focus();
            }
            for (id, n, items) in [
                (
                    "filter",
                    &mut self.home_filter,
                    ["全部工程", "待完成", "原媒体缺失"],
                ),
                ("sort", &mut self.sort, ["最近编辑", "名称", "字幕数量"]),
            ] {
                ComboBox::from_id_salt(id)
                    .width(125.)
                    .selected_text(items[*n])
                    .show_ui(u, |u| {
                        for (i, t) in items.iter().enumerate() {
                            u.selectable_value(n, i, *t);
                        }
                    });
            }
            if u.add(quiet("刷新")).clicked() {
                self.refresh();
            }
        });
        if self.error {
            u.colored_label(WARN, &self.message);
        } else if let Some(path) = &self.last_output {
            u.horizontal(|u| {
                hint(u, &self.message);
                if u.button("打开导出目录").clicked() {
                    open_folder(path.parent().unwrap());
                }
            });
        }
        let q = self.search.to_lowercase();
        let mut found = self
            .cards
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                (q.is_empty()
                    || c.label.to_lowercase().contains(&q)
                    || c.media.to_string_lossy().to_lowercase().contains(&q))
                    && match self.home_filter {
                        1 => c.detail.contains('待'),
                        2 => c.missing,
                        _ => true,
                    }
            })
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        if self.sort == 1 {
            found.sort_by_key(|i| self.cards[*i].label.clone())
        } else if self.sort == 2 {
            found.sort_by_key(|i| std::cmp::Reverse(self.cards[*i].count));
        }
        if !found.contains(&self.home_index) {
            self.home_index = found.first().copied().unwrap_or(0);
        }
        let mut open = None;
        let avail = (u.available_height() - 75.).max(210.);
        let cols = ((u.available_width() - 10.) / 265.).floor().max(1.) as usize;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .max_height(avail)
            .show(u, |u| {
                if found.is_empty() {
                    u.vertical_centered(|u| {
                        u.add_space(65.);
                        title(
                            u,
                            if self.trash {
                                "回收站为空"
                            } else {
                                "没有匹配的工程"
                            },
                        );
                    });
                }
                u.spacing_mut().item_spacing = vec2(4., 4.);
                for row in found.chunks(cols) {
                    u.horizontal(|u| {
                        for &i in row {
                            let card = &self.cards[i];
                            let selected = self.home_index == i;
                            let (r, resp) = u.allocate_exact_size(vec2(261., 241.), Sense::click());
                            let p = u.painter();
                            p.rect(
                                r,
                                10,
                                if selected {
                                    Color32::from_rgb(255, 248, 244)
                                } else {
                                    WHITE
                                },
                                Stroke::new(
                                    1_f32,
                                    if selected || resp.hovered() {
                                        MINT
                                    } else {
                                        LINE
                                    },
                                ),
                                StrokeKind::Inside,
                            );
                            let image =
                                Rect::from_min_size(r.min + vec2(10., 10.), vec2(241., 130.));
                            if let Some(tex) = self.covers.get(&card.path) {
                                p.add(
                                    egui::epaint::RectShape::filled(image, 7, WHITE).with_texture(
                                        tex.id(),
                                        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                                    ),
                                );
                            } else {
                                p.rect_filled(image, 7, Color32::from_rgb(39, 39, 38));
                                p.text(
                                    image.center(),
                                    Align2::CENTER_CENTER,
                                    "字",
                                    heavy(34.),
                                    MINT,
                                );
                            }
                            let mut job = egui::text::LayoutJob::simple(
                                card.label.clone(),
                                heavy(14.),
                                INK,
                                234.,
                            );
                            job.wrap.max_rows = 1;
                            job.wrap.break_anywhere = true;
                            p.galley(r.min + vec2(12., 154.), p.layout_job(job), INK);
                            p.text(
                                r.min + vec2(12., 179.),
                                Align2::LEFT_TOP,
                                format!("{} 条字幕  ·  {}", card.count, card.time),
                                FontId::proportional(11.),
                                DIM,
                            );
                            p.text(
                                r.min + vec2(12., 204.),
                                Align2::LEFT_TOP,
                                &card.detail,
                                FontId::proportional(11.),
                                if card.missing {
                                    WARN
                                } else {
                                    Color32::from_rgb(109, 114, 92)
                                },
                            );
                            if resp.clicked() || resp.secondary_clicked() {
                                self.home_index = i;
                            }
                            if resp.double_clicked() && !self.trash {
                                open = Some(card.path.clone());
                            }
                            resp.clone().on_hover_text(card.media.display().to_string());
                            resp.context_menu(|u| {
                                if u.button("打开工程文件夹").clicked() {
                                    open_folder(card.path.parent().unwrap());
                                    u.close_menu();
                                }
                            });
                        }
                    });
                }
            });
        u.horizontal(|u| {
            hint(u, format!("{} / {} 个工程", found.len(), self.cards.len()));
            if let Some(card) = self
                .cards
                .get(self.home_index)
                .filter(|_| !found.is_empty())
            {
                let path = card.path.clone();
                right(u, |u| {
                    u.add_enabled_ui(!self.busy(), |u| {
                        if self.trash {
                            if primary(u, "恢复工程") {
                                self.attempt(|s| {
                                    trash(&s.root, &path, true)?;
                                    s.refresh();
                                    Ok(())
                                });
                            }
                        } else {
                            if u.add(quiet("移至回收站")).clicked() {
                                self.target = path.clone();
                                self.dialog = Dialog::Trash;
                            }
                            if u.button("重命名").clicked() {
                                self.rename = name(&path);
                                self.target = path.clone();
                                self.rename_project = true;
                                self.blank = false;
                                self.dialog = Dialog::Name;
                            }
                            if primary(u, "打开工程") {
                                open = Some(path);
                            }
                        }
                    });
                });
            }
        });
        if let Some(p) = open {
            self.input_paths(vec![p]);
        }
    }
    fn preview_ui(&mut self, u: &mut Ui) {
        let width = u.available_width();
        let h = (u.available_height() - 42.).max(60.);
        let (r, response) = u.allocate_exact_size(vec2(width, h), Sense::click_and_drag());
        let painter = u.painter_at(r);
        painter.rect_filled(r, 0, NIGHT);
        if let Some(tx) = &self.player.texture {
            let w = (h * 16. / 9.).min(width);
            let dest = Rect::from_center_size(r.center(), vec2(w, w * 9. / 16.));
            painter.image(
                tx.id(),
                dest,
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                WHITE,
            );
        } else if !self.player.info.video {
            let t = if self.player.info.duration == 0. {
                "原媒体不可用"
            } else if self.audio.is_some() && self.doc.as_ref().is_some_and(|d| !d.video.is_file())
            {
                "缓存音频"
            } else {
                "音频预览"
            };
            painter.text(
                r.center_top() + vec2(0., 25.),
                Align2::CENTER_CENTER,
                t,
                FontId::proportional(13.),
                MINT,
            );
        }
        let at = self.player.at;
        let index = self.cues().partition_point(|q| q.start <= at);
        let active = index
            .checked_sub(1)
            .and_then(|i| self.cues().get(i))
            .filter(|q| q.end > at);
        let sample;
        let cue = if active.is_none()
            && self.tab == 1
            && !self.player.playing
            && self.player.info.video
            && flag(&self.opts, "show_sample", true)
        {
            let mut q = Cue::new(0., 1., "Every voice deserves to be heard.", "English");
            q.translation = "让每一句，都有字幕。".into();
            sample = q;
            Some(&sample)
        } else {
            active
        };
        let script = cue
            .filter(|_| self.player.info.video && !self.player.playing && !response.dragged())
            .map(|q| {
                let mut q = q.clone();
                q.start = 0.;
                q.end = 1.;
                // A pending translation can still be previewed as original text.
                q.language.clear();
                q.translation_error.clear();
                crate::formats::burn_script(&[q], &self.mode, &self.opts, false)
            })
            .and_then(Result::ok);
        let fallback = cue.cloned();
        if let Some(id) = script.and_then(|s| self.player.caption.draw(&self.root, u.ctx(), s)) {
            let w = (h * 16. / 9.).min(width);
            painter.image(
                id,
                Rect::from_center_size(r.center(), vec2(w, w * 9. / 16.)),
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                WHITE,
            );
        } else if let Some(q) = fallback.as_ref() {
            let style = &self.opts["subtitle_style"];
            let scale = if self.player.info.video {
                h / 720.
            } else {
                0.6
            };
            let screen_width = if self.player.info.video {
                (h * 16. / 9.).min(width)
            } else {
                width
            };
            let sub = if self.player.info.video {
                r.center_top()
                    + vec2(
                        (number(style, "x", 50.) as f32 / 100. - 0.5) * screen_width,
                        h * (number(style, "y", 95.) as f32 / 100.),
                    )
            } else {
                r.center() + vec2(0., 23.)
            };
            let color =
                |k: &str, default: Color32| Color32::from_hex(text(style, k)).unwrap_or(default);
            let alpha = (number(style, "opacity", 100.) / 100.).clamp(0., 1.) as f32;
            let opacity = (number(style, "background_opacity", 0.) / 100.).clamp(0., 1.) as f32;
            let max_width =
                screen_width * (number(style, "width", 90.).clamp(10., 100.) as f32 / 100.);
            let mut lines = vec![];
            if !q.speaker.is_empty() {
                lines.push((
                    q.speaker.as_str(),
                    Color32::from_hex(text(&self.opts["speaker_colors"], &q.speaker))
                        .unwrap_or(MINT),
                    "font_size",
                ));
            }
            if self.mode != "translated" || q.translation.is_empty() {
                lines.push((q.text.as_str(), color("color", WHITE), "font_size"));
            }
            if self.mode != "original"
                && !q.translation.is_empty()
                && (q.text != q.translation || self.mode == "translated")
            {
                lines.push((
                    q.translation.as_str(),
                    color("translation_color", Color32::from_rgb(255, 221, 166)),
                    "translation_size",
                ));
            }
            let padding = number(style, "padding", 10.).clamp(0., 40.) as f32 * scale;
            let radius = number(style, "radius", 8.).clamp(0., 40.) as f32 * scale;
            let spacing = number(style, "line_spacing", 5.).clamp(0., 40.) as f32 * scale;
            let mut y = sub.y;
            let background = painter.add(Shape::Noop);
            let mut bounds = Rect::NOTHING;
            for (line, col, size) in lines.into_iter().rev() {
                let size = (scale * number(style, size, 30.).clamp(8., 120.) as f32).max(8.);
                let font = if flag(style, "bold", true) {
                    heavy(size)
                } else {
                    FontId::proportional(size)
                };
                let galley =
                    painter.layout(line.to_owned(), font, col.gamma_multiply(alpha), max_width);
                let dx = match text(style, "alignment") {
                    "left" => -max_width / 2.,
                    "right" => max_width / 2. - galley.size().x,
                    _ => -galley.size().x / 2.,
                };
                let pos = pos2(sub.x + dx, y - galley.size().y);
                bounds = bounds.union(Rect::from_min_size(pos, galley.size()));
                let shadow = scale * number(style, "shadow", 2.) as f32;
                if shadow > 0. {
                    painter.galley_with_override_text_color(
                        pos + vec2(shadow, shadow),
                        galley.clone(),
                        color("shadow_color", Color32::BLACK).gamma_multiply(alpha),
                    );
                }
                let stroke = scale * number(style, "outline", 2.) as f32;
                if stroke > 0. {
                    for offset in [
                        vec2(stroke, 0.),
                        vec2(-stroke, 0.),
                        vec2(0., stroke),
                        vec2(0., -stroke),
                    ] {
                        painter.galley_with_override_text_color(
                            pos + offset,
                            galley.clone(),
                            color("outline_color", Color32::BLACK).gamma_multiply(alpha),
                        );
                    }
                }
                painter.galley(pos, galley, col);
                y = pos.y - spacing;
            }
            if opacity > 0. && bounds.is_positive() {
                painter.set(
                    background,
                    Shape::rect_filled(
                        bounds.expand(padding),
                        radius,
                        color("background_color", Color32::from_rgb(33, 26, 23))
                            .gamma_multiply(opacity * alpha),
                    ),
                );
            }
        }
        if response.dragged() && !self.busy() {
            if let Some(v) = response.interact_pointer_pos() {
                self.player.pause();
                let opts = &mut self.opts["subtitle_style"];
                opts["x"] = serde_json::json!((50.
                    + 100. * (v.x - r.center().x) / (h * 16. / 9.).min(width))
                .clamp(0., 100.));
                opts["y"] = serde_json::json!((100. * (v.y - r.top()) / h).clamp(0., 100.));
                self.edited();
            }
        } else if response.clicked() {
            self.attempt(Self::toggle);
        }
        u.horizontal(|u| {
            if u.add_sized(
                [62., 32.],
                Button::new(if self.player.playing {
                    "暂停"
                } else {
                    "播放"
                }),
            )
            .clicked()
            {
                self.attempt(Self::toggle);
            }
            let dur = self.player.info.duration;
            let clock = |t: f64| {
                let s = stamp(t);
                if t >= 3600. {
                    s[..8].to_string()
                } else {
                    s[3..8].to_string()
                }
            };
            let w = (u.available_width() - if dur >= 3600. { 290. } else { 253. }).max(55.);
            let (bar, response) = u.allocate_exact_size(vec2(w, 30.), Sense::click_and_drag());
            let rail = bar.shrink2(vec2(6., 0.));
            if response.clicked() || response.drag_stopped() {
                if let Some(pt) = response.interact_pointer_pos() {
                    self.player
                        .seek(dur * ((pt.x - rail.left()) / rail.width()).clamp(0., 1.) as f64);
                }
            } else if response.dragged() {
                if let Some(pt) = response.interact_pointer_pos() {
                    self.player.pause();
                    self.player.at =
                        dur * ((pt.x - rail.left()) / rail.width()).clamp(0., 1.) as f64;
                }
            }
            let x =
                rail.left() + rail.width() * (self.player.at / dur.max(0.001)).clamp(0., 1.) as f32;
            u.painter()
                .hline(rail.x_range(), rail.center().y, Stroke::new(3_f32, LINE));
            u.painter()
                .hline(rail.left()..=x, rail.center().y, Stroke::new(3_f32, ACCENT));
            u.painter().circle_filled(
                pos2(x, rail.center().y),
                if response.hovered() { 7. } else { 6. },
                ACCENT,
            );
            hint(u, format!("{}  /  {}", clock(self.player.at), clock(dur)));
            let old = self.player.speed;
            ComboBox::from_id_salt("speed")
                .width(77.)
                .selected_text(format!("{}×", self.player.speed))
                .show_ui(u, |u| {
                    for x in [0.5, 0.75, 1., 1.25, 1.5, 1.75, 2.] {
                        u.selectable_value(&mut self.player.speed, x, format!("{x}×"));
                    }
                });
            if old != self.player.speed {
                self.player.pause();
                self.edited();
            }
            u.menu_button("声音…", |u| {
                u.spacing_mut().slider_width = 120.;
                u.label("系统默认输出");
                u.add(Slider::new(&mut self.player.volume, 0.0..=1.).text("音量"));
            });
        });
    }
    fn wave_ui(&mut self, u: &mut Ui) {
        if self.audio.is_none() {
            u.horizontal(|u| {
                if self.player.info.tracks > 0 && u.button("生成音频波形").clicked() {
                    self.attempt(|s| s.start(Action::Prepare));
                }
                hint(u, "从当前音轨生成一次缓存，之后可以拖动波形调整字幕时间");
            });
            return;
        }
        let (r, resp) =
            u.allocate_exact_size(vec2(u.available_width(), 52.), Sense::click_and_drag());
        let p = u.painter_at(r);
        p.rect_filled(r, 6, BG);
        let (start, end) = self.wave_window;
        let x = |t: f64| r.left() + r.width() * ((t - start) / (end - start).max(0.001)) as f32;
        let t =
            |xx: f32| start + (end - start) * ((xx - r.left()) / r.width()).clamp(0., 1.) as f64;
        if let Some(q) = self.cues().get(self.row).cloned() {
            let (a, b) = match self.drag {
                Some((true, v)) => (v, q.end),
                Some((false, v)) => (q.start, v),
                _ => (q.start, q.end),
            };
            p.rect_filled(
                Rect::from_min_max(pos2(x(a), r.top()), pos2(x(b), r.bottom())),
                0,
                TINT,
            );
            for xx in [x(a), x(b)] {
                p.vline(xx, r.y_range(), Stroke::new(3_f32, TEAL));
            }
            if let Some(at) = resp.interact_pointer_pos() {
                if resp.drag_started() && !self.busy() {
                    let px = at.x - resp.drag_delta().x;
                    if (px - x(a)).abs().min((px - x(b)).abs()) < 15. {
                        self.drag = Some(((px - x(a)).abs() < (px - x(b)).abs(), t(at.x)));
                    }
                }
                if let Some((_left, val)) = &mut self.drag {
                    *val = sec(ms(t(at.x)));
                    if resp.drag_stopped() {
                        let mut cues = self.cues().to_vec();
                        let (left, v) = self.drag.take().unwrap();
                        if left {
                            cues[self.row].start = v;
                        } else {
                            cues[self.row].end = v;
                        }
                        cues[self.row].reviewed = false;
                        cues[self.row].estimated = false;
                        self.attempt(|s| s.apply(cues));
                    }
                }
            }
        }
        for (i, &h) in self.wave.iter().enumerate() {
            let xx = r.left() + r.width() * i as f32 / self.wave.len() as f32;
            let a = (h.sqrt() * 21.).max(1.);
            p.vline(
                xx,
                r.center().y - a..=r.center().y + a,
                Stroke::new(1_f32, TEAL),
            );
        }
        p.vline(x(self.player.at), r.y_range(), Stroke::new(2_f32, WARN));
        if resp.clicked() {
            if let Some(pt) = resp.interact_pointer_pos() {
                self.player.seek(t(pt.x));
            }
        }
    }
    fn table(&mut self, u: &mut Ui) {
        u.horizontal(|u| {
            title(u, format!("字幕  ·  {} 条", self.cues().len()));
            let search = u.add(
                TextEdit::singleline(&mut self.query)
                    .hint_text("搜索原文或译文…   Ctrl+F")
                    .desired_width((u.available_width() - 205.).max(80.))
                    .margin(Margin::symmetric(8, 7)),
            );
            if self.show_search {
                search.request_focus();
                self.show_search = false;
            }
            let labels = [
                "全部字幕",
                "待翻译 / 待重试",
                "质量提示",
                "未校对",
                "已校对",
            ];
            let old = self.filter;
            ComboBox::from_id_salt("filter")
                .width(155.)
                .selected_text(labels[self.filter])
                .show_ui(u, |u| {
                    for (i, l) in labels.iter().enumerate() {
                        u.selectable_value(&mut self.filter, i, *l);
                    }
                });
            if search.changed() || self.filter != old {
                self.refilter();
                self.edited();
            }
        });
        if self.cues().is_empty() {
            u.vertical_centered(|u| {
                u.add_space(14.);
                title(u, "字幕将在这里出现");
                hint(u, "生成或导入字幕后，可在这里修改文字、时间轴和译文。");
                if u.add(secondary("已有字幕？导入 SRT")).clicked() {
                    self.srt();
                }
            });
            return;
        }
        u.horizontal(|u| {
            if u.add(quiet(if self.expanded {
                "收起修改工具"
            } else {
                "更多修改工具"
            }))
            .clicked()
            {
                self.expanded = !self.expanded;
            }
            if self.selected.len() > 1 {
                hint(
                    u,
                    format!("已选 {} 条 · 右键查看更多操作", self.selected.len()),
                );
            } else {
                hint(u, "单击定位 · 双击编辑 · 空格播放 · 修改自动保存");
            }
            right(u, |u| {
                if u.button("导入 SRT").clicked() {
                    self.srt();
                }
                if self.cues().iter().any(Cue::pending) && u.add(secondary("继续翻译")).clicked()
                {
                    self.attempt(|s| s.start(Action::Translate(vec![])));
                }
            });
        });
        if self.expanded {
            u.horizontal_wrapped(|u| {
                if u.add_enabled(!self.undo.is_empty(), quiet("撤销"))
                    .clicked()
                {
                    self.undo(false);
                }
                if u.add_enabled(!self.redo.is_empty(), quiet("重做"))
                    .clicked()
                {
                    self.undo(true);
                }
                for label in ["合并", "拆分字幕", "重译所选"] {
                    if u.add(quiet(label)).clicked() {
                        self.attempt(|s| s.selected_action(label));
                    }
                }
                if u.add(quiet("重新分段")).clicked() {
                    self.attempt(|s| s.start(Action::Rebuild));
                }
                if u.add(quiet("查找替换")).clicked() {
                    self.attempt(|s| {
                        s.finish_draft()?;
                        s.dialog = Dialog::Replace;
                        Ok(())
                    });
                }
                if u.add(quiet("按字幕切片")).clicked() {
                    self.attempt(|s| s.clip(true));
                }
                u.menu_button("更多…", |u| self.row_menu(u));
            });
            u.horizontal_wrapped(|u| {
                if u.add(quiet("上一条")).clicked() {
                    self.navigate(false);
                }
                if u.add(quiet("下一条")).clicked() {
                    self.navigate(true);
                }
                if u.add(quiet("标记已校对")).clicked() {
                    self.attempt(|s| s.review(false));
                }
                if u.add(secondary("确认并下一条")).clicked() {
                    self.attempt(|s| s.review(true));
                }
                u.checkbox(&mut self.loop_cue, "循环当前");
                u.checkbox(&mut self.advance, "编辑后下一条");
            });
        }
        let show_wave = self.show_wave && u.available_height() > 148.;
        let body_w = (u.available_width() - 9.).max(430.);
        let dual = flag(&self.opts, "bilingual", false)
            || self.mode != "original"
            || self
                .cues()
                .get(self.row)
                .is_some_and(|c| !c.translation.is_empty());
        let part = (body_w - 366.) / if dual { 2. } else { 1. };
        let offsets = [
            0.,
            36.,
            140.,
            244.,
            244. + part,
            body_w - 122.,
            body_w - 62.,
        ];
        let widths = [36., 104., 104., part, part, 60., 62.];
        let (head, _) = u.allocate_exact_size(vec2(body_w, 32.), Sense::hover());
        let pos = |r: Rect, i: usize| pos2(r.left() + offsets[i] + widths[i] / 2., r.center().y);
        u.painter()
            .rect_filled(head, 0, Color32::from_rgb(246, 244, 241));
        for (i, t) in ["#", "开始", "结束", "原文", "中文译文", "检查", "校对"]
            .iter()
            .enumerate()
        {
            if i != 4 || dual {
                u.painter().text(
                    pos(head, i),
                    Align2::CENTER_CENTER,
                    t,
                    FontId::proportional(11.),
                    DIM,
                );
            }
        }
        let height = (u.available_height() - if show_wave { 60. } else { 0. }).max(35.);
        let mut area = ScrollArea::vertical()
            .auto_shrink([false, false])
            .max_height(height)
            .id_salt("cues");
        let row_h = if part < 235. { 48. } else { 34. };
        if self.scroll {
            if let Ok(i) = self.matches.binary_search(&self.row) {
                area = area.vertical_scroll_offset((i as f32 * row_h - height / 2.).max(0.));
            }
            self.scroll = false;
        }
        let active = self
            .cues()
            .partition_point(|q| q.start <= self.player.at)
            .checked_sub(1);
        let mut event = None;
        u.spacing_mut().item_spacing.y = 0.;
        area.show_rows(u, row_h, self.matches.len(), |u, range| {
            for j in range {
                let i = self.matches[j];
                let q = &self.cues()[i];
                let (rect, response) = u.allocate_exact_size(vec2(body_w, row_h), Sense::click());
                let p = u.painter();
                if self.selected.contains(&i) {
                    p.rect_filled(rect, 0, TINT);
                } else if response.hovered() {
                    p.rect_filled(rect, 0, BG);
                } else if j % 2 == 1 {
                    p.rect_filled(rect, 0, Color32::from_rgb(253, 251, 249));
                }
                if active == Some(i) && self.player.at < q.end {
                    p.vline(rect.left() + 2., rect.y_range(), Stroke::new(2_f32, ACCENT));
                }
                p.hline(rect.x_range(), rect.bottom(), Stroke::new(0.6_f32, LINE));
                for (k, s) in [
                    (0, (i + 1).to_string()),
                    (1, stamp(q.start).replace('.', ",")),
                    (2, stamp(q.end).replace('.', ",")),
                ] {
                    p.text(
                        pos(rect, k),
                        Align2::CENTER_CENTER,
                        s,
                        FontId::proportional(12.),
                        Color32::from_rgb(140, 123, 113),
                    );
                }
                for (col, s) in [(3, &q.text), (4, &q.translation)] {
                    if col == 4 && !dual {
                        continue;
                    }
                    let body = if col == 3 && !q.speaker.is_empty() {
                        format!("{}  {}", q.speaker, s)
                    } else {
                        s.clone()
                    };
                    let mut job = egui::text::LayoutJob::simple(
                        body,
                        FontId::proportional(13.),
                        INK,
                        part - 14.,
                    );
                    job.wrap.max_rows = 2;
                    job.wrap.break_anywhere = false;
                    let g = p.layout_job(job);
                    p.galley(
                        pos2(
                            rect.left() + offsets[col] + 7.,
                            rect.center().y - g.size().y / 2.,
                        ),
                        g,
                        INK,
                    );
                }
                let issues = q.issues(i.checked_sub(1).map(|j| &self.cues()[j]));
                let issue = issues.first().copied().unwrap_or_default();
                let (status, color) = if !issue.is_empty() {
                    (issue, WARN)
                } else if dual && q.pending() {
                    ("待翻译", WARN)
                } else {
                    ("正常", Color32::from_rgb(173, 165, 158))
                };
                p.text(
                    pos(rect, 5),
                    Align2::CENTER_CENTER,
                    status,
                    FontId::proportional(12.),
                    color,
                );
                p.text(
                    pos(rect, 6),
                    Align2::CENTER_CENTER,
                    if q.reviewed { "已校对" } else { "未校对" },
                    FontId::proportional(12.),
                    if q.reviewed {
                        Color32::from_rgb(57, 116, 92)
                    } else {
                        Color32::from_rgb(173, 165, 158)
                    },
                );
                if response.clicked() || response.secondary_clicked() && !self.selected.contains(&i)
                {
                    let m = u.input(|x| x.modifiers);
                    event = Some((i, m.shift, m.ctrl, response.double_clicked()));
                }
                response.clone().on_hover_text(format!(
                    "{}\n{}  {}",
                    q.body("bilingual"),
                    issues.join(" · "),
                    q.translation_error
                ));
                response.context_menu(|u| {
                    self.row_menu(u);
                });
            }
        });
        if show_wave {
            u.add_space(5.);
            u.add_enabled_ui(self.draft.is_none(), |u| self.wave_ui(u));
        }
        if let Some((i, shift, ctrl, dbl)) = event {
            self.select(i, shift, ctrl, true);
            if dbl {
                self.draft();
            }
        }
    }
    fn editor(&mut self, u: &mut Ui) {
        if self.doc.is_none() {
            self.page = Page::Home;
            return;
        }
        let count = self.cues().len();
        let has = count > 0;
        let blank = self
            .doc
            .as_ref()
            .is_some_and(|d| d.video.as_os_str().is_empty());
        let incomplete = self
            .doc
            .as_ref()
            .is_some_and(|d| matches!(d.status.as_str(), "recognizing" | "aligning"));
        let pending = self.mode != "original" && self.cues().iter().any(Cue::pending);
        let video = self.player.info.video;
        let old = self.tab;
        u.horizontal(|u| {
            for (i, s) in ["1   选视频、生成字幕", "2   检查字幕", "3   保存成品"]
                .iter()
                .enumerate()
            {
                if i != 0 {
                    hint(u, "›");
                }
                if u.add_sized(
                    [if i == 0 { 150. } else { 108. }, 34.],
                    step(s, i == self.tab),
                )
                .clicked()
                {
                    self.tab = i;
                }
            }
            right(u, |u| {
                hint(
                    u,
                    if !has {
                        "导入视频或音频后即可生成字幕".into()
                    } else {
                        format!("{count} 条字幕 · 校对后即可导出")
                    },
                )
            });
        });
        u.add_space(4.);
        let (heading, sub, btn) = if blank {
            (
                "先选一个视频或音频",
                "文件选好后会自动创建工程，名称使用文件名。",
                "选择视频或音频",
            )
        } else if incomplete {
            (
                "上次的字幕还没有生成完",
                "已完成的进度已保存，继续即可。",
                "继续生成字幕",
            )
        } else if !has {
            (
                "文件已选好，可以生成字幕了",
                "语言不确定就用“自动识别”。默认已选智能断句，其余选项通常不用改。",
                "开始生成字幕",
            )
        } else if pending {
            (
                "还有中文字幕待补全",
                "补全只处理缺少的译文，也可以先保存原文。",
                "补全中文字幕",
            )
        } else if self.tab == 0 {
            (
                "字幕已经生成",
                "字幕已经自动保存。下一步试听几句，检查文字有没有识别错。",
                "下一步：检查字幕",
            )
        } else if self.tab == 1 {
            (
                "试听、改错，满意后保存成品",
                "单击一条字幕定位，点「播放」试听；双击文字修改。修改会自动保存。",
                "下一步：保存成品",
            )
        } else if video {
            (
                "选一种方式保存成品",
                "想发给别人直接播放，选带字幕的视频；想在播放器或剪辑软件中使用，选字幕文件。",
                "保存带字幕的视频",
            )
        } else {
            (
                "把字幕保存成文件",
                "音频文件可以保存 SRT / VTT / ASS 字幕，供播放器或剪辑软件使用。",
                "保存字幕文件",
            )
        };
        let also_subtitles = self.tab == 2 && has && video;
        box_frame()
            .fill(Color32::from_rgb(255, 248, 243))
            .inner_margin(Margin::symmetric(16, 10))
            .stroke(Stroke::new(1_f32, Color32::from_rgb(240, 220, 207)))
            .show(u, |u| {
                u.set_width(u.available_width());
                u.horizontal_top(|u| {
                    let space = u.available_width() - 146.;
                    u.allocate_ui_with_layout(
                        vec2(space, 38.),
                        Layout::top_down(Align::Min),
                        |u| {
                            u.set_width(space);
                            u.spacing_mut().item_spacing.y = if also_subtitles { 18. } else { 2. };
                            if also_subtitles {
                                u.add_space(6.);
                            }
                            title(u, heading);
                            hint(u, sub);
                        },
                    );
                    u.allocate_ui_with_layout(
                        vec2(138., 38.),
                        Layout::top_down(Align::Center),
                        |u| {
                            u.set_width(138.);
                            u.spacing_mut().item_spacing.y = 1.;
                            u.add_enabled_ui(!self.busy(), |u| {
                                if u.add_sized([138., 38.], primary_btn(btn)).clicked() {
                                    if blank {
                                        self.input_paths(pick());
                                    } else if incomplete || !has {
                                        self.attempt(|s| {
                                            s.start(Action::Generate(incomplete, false))
                                        });
                                    } else if pending {
                                        self.attempt(|s| s.start(Action::Translate(vec![])));
                                    } else if self.tab < 2 {
                                        self.tab += 1;
                                    } else if video {
                                        self.attempt(Self::save_video);
                                    } else {
                                        self.attempt(Self::save_dialog);
                                    }
                                }
                                if also_subtitles && u.add(quiet("保存字幕文件")).clicked() {
                                    self.attempt(Self::save_dialog);
                                }
                            });
                        },
                    );
                });
            });
        if old != self.tab {
            if let Err(e) = self.finish_draft() {
                self.tab = old;
                self.fail(e);
            }
            self.edited();
            self.preview_height = 0.;
        }
        u.add_space(4.);
        let w = u.available_width();
        let h = u.available_height();
        let left = w - 338.;
        let default_h = if self.tab == 1 { h * 0.43 } else { h * 0.54 };
        let top = if blank {
            h
        } else if self.collapsed {
            58.
        } else {
            if self.preview_height > 0. {
                self.preview_height
            } else {
                default_h
            }
            .clamp(183., (h - 177.).max(183.))
        };
        u.spacing_mut().item_spacing.x = 14.;
        u.horizontal_top(|u|{
            u.allocate_ui_with_layout(vec2(left,h),Layout::top_down(Align::Min),|u|{
                u.spacing_mut().item_spacing=vec2(8.,7.);
                box_frame().inner_margin(Margin::symmetric(12,9)).show(u,|u|{
                    u.set_width(left-26.);u.set_height(top-20.);
                    if blank{
                        Frame::new().fill(NIGHT).corner_radius(8).show(u,|u|{
                            u.set_width(left-26.);u.set_height(top-20.);
                            u.vertical_centered(|u|{u.add_space((top*0.5-109.).max(5.));u.label(bold("＋",38.).color(MINT));u.label(bold("从一个视频开始",25.).color(WHITE));u.label(RichText::new("拖入视频或音频，自动识别并生成字幕\n已有 SRT 字幕？导入视频后拖入。").color(Color32::LIGHT_GRAY));
                                if primary(u,"导入视频或音频"){self.input_paths(pick());}
                                if u.add(Button::new(RichText::new("继续已有工程 →").color(WHITE)).frame(false)).clicked(){self.attempt(|s|s.switch(Page::Home));}
                            });
                        });
                    }else{
                        u.horizontal(|u|{
                            title(u,"画面预览");if u.add(secondary("快速切片")).clicked(){self.attempt(|s|s.clip(false));}
                            right(u,|u|{
                                let old=self.mode.clone();mode_picker(u,&mut self.mode);if self.mode!=old{self.edited();}
                                hint(u,"显示内容");
                                if u.add(quiet(if self.collapsed{"展开画面"}else{"收起画面"})).clicked(){self.collapsed = !self.collapsed;self.edited();}
                            });
                        });
                        if !self.collapsed{self.preview_ui(u);}
                    }
                });
                if !blank{
                    let split=Rect::from_min_size(u.next_widget_position()-vec2(0.,7.),vec2(left,6.));
                    let drag=u.interact(split,u.id().with("split"),Sense::drag()).on_hover_cursor(CursorIcon::ResizeVertical);
                    u.painter().rect_filled(split,1,if drag.hovered(){MINT}else{LINE});
                    if drag.dragged(){self.preview_height=top+drag.drag_delta().y;self.collapsed=false;}
                    box_frame().show(u,|u|{
                        u.set_width(left-26.);u.set_height((h-top-33.).max(90.));u.add_enabled_ui(!self.busy(),|u|self.table(u));
                    });
                }
            });
            u.allocate_ui_with_layout(vec2(324.,h),Layout::top_down(Align::Min),|u|{
                box_frame().inner_margin(19).show(u,|u|{
                    u.set_width(284.);u.set_height(h-40.);u.spacing_mut().item_spacing=vec2(7.,11.);
                    ScrollArea::vertical().id_salt(("inspector",self.tab)).show(u,|u|{u.add_enabled_ui(!self.busy(),|u|self.inspector(u));});
                });
            });
        });
    }
}
pub fn mode_picker(u: &mut Ui, v: &mut String) {
    let items = [
        ("original", "原文字幕"),
        ("bilingual", "双语字幕"),
        ("translated", "中文字幕"),
    ];
    ComboBox::from_id_salt("mode")
        .width(if u.layout().is_horizontal() {
            130.
        } else {
            u.available_width()
        })
        .selected_text(
            items
                .iter()
                .find(|x| x.0 == v)
                .map(|x| x.1)
                .unwrap_or("原文字幕"),
        )
        .show_ui(u, |u| {
            for (k, t) in items {
                u.selectable_value(v, k.into(), t);
            }
        });
}
impl eframe::App for Studio {
    fn clear_color(&self, _: &Visuals) -> [f32; 4] {
        BG.to_normalized_gamma_f32()
    }
    fn update(&mut self, c: &Context, _: &mut eframe::Frame) {
        if c.cumulative_pass_nr() == 0 {
            crate::fonts(c);
        }
        self.attempt(|s| s.tick(c));
        if !self.preview
            && self.temporary.is_some()
            && self.dialog == Dialog::Closed
            && !self.busy()
        {
            let last = (self.message.clone(), self.error, self.last_output.take());
            self.doc = None;
            self.temporary = None;
            self.player = Player::new(&self.root);
            if let Some(d) = self.prior_doc.take() {
                self.attempt(|s| s.open(d));
            }
            self.page = Page::Home;
            self.message = last.0;
            self.error = last.1;
            self.last_output = last.2;
        }
        if c.input(|i| i.viewport().close_requested()) {
            if let Some(a) = &self.active {
                a.stop.store(true, Ordering::Relaxed);
                self.running = false;
                c.send_viewport_cmd(ViewportCommand::CancelClose);
                self.info("正在取消任务，进度保存后可关闭");
            } else if let Err(e) = self.flush() {
                self.fail(e);
                c.send_viewport_cmd(ViewportCommand::CancelClose);
            }
        }
        let dropped = c.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect::<Vec<_>>()
        });
        if !dropped.is_empty() && self.dialog == Dialog::Closed {
            self.input_paths(dropped);
        }
        self.keyboard(c);
        self.chrome(c);
        CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(BG)
                    .inner_margin(if self.page == Page::Home {
                        Margin::symmetric(30, 28)
                    } else {
                        Margin::symmetric(20, 12)
                    }),
            )
            .show(c, |u| match self.page {
                Page::Home => self.home(u),
                Page::Editor => self.editor(u),
                Page::Queue => self.queue_ui(u),
                Page::Settings => self.settings_ui(u),
            });
        if self.dialog != Dialog::Closed {
            self.dialog_ui(c);
        }
        if let Some((path, n)) = &mut self.screenshot {
            *n += 1;
            c.request_repaint_after(Duration::from_millis(60));
            let capture = if self.page == Page::Home || self.dialog == Dialog::Clip {
                20
            } else {
                6
            };
            if *n == capture {
                c.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
            }
            let screenshot = c.input(|i| {
                i.events.iter().find_map(|e| {
                    if let Event::Screenshot { image, .. } = e {
                        Some(image.clone())
                    } else {
                        None
                    }
                })
            });
            if let Some(image) = screenshot {
                let data: Vec<_> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                if let Some(buf) =
                    image::RgbaImage::from_raw(image.width() as u32, image.height() as u32, data)
                {
                    let _ = image::imageops::resize(
                        &buf,
                        (image.width() as f32 / c.pixels_per_point()) as u32,
                        (image.height() as f32 / c.pixels_per_point()) as u32,
                        image::imageops::FilterType::Triangle,
                    )
                    .save(&*path);
                }
                c.send_viewport_cmd(ViewportCommand::Close);
            }
            if *n > 100 {
                c.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }
}
