use super::{Desktop, Duration, Instant, Jump, Page, TITLE, Value, icon, json, tray};
use egui::{
    self, Color32, FontFamily, FontId, Frame, RichText, Sense, Stroke, TextStyle, Ui, vec2,
};
use std::fs;

const BLUE: Color32 = Color32::from_rgb(38, 98, 218);
pub(super) fn bytes(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let mut size = n as f64;
    for unit in ["KB", "MB", "GB", "TB", "PB"] {
        size /= 1024.;
        if size < 1024. || unit == "PB" {
            return format!("{size:.1} {unit}");
        }
    }
    unreachable!()
}
pub(super) fn date(epoch: i64) -> String {
    if epoch <= 0 {
        return "—".into();
    }
    chrono::DateTime::from_timestamp(epoch, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%m/%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}
pub(super) fn directory(ui: &mut Ui, dir: &mut String) {
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(dir)
                .hint_text("选择本地保存目录")
                .desired_width((ui.available_width() - 104.).max(120.)),
        );
        if ui.button("选择目录").clicked() {
            #[cfg(windows)]
            {
                let mut dlg = rfd::FileDialog::new().set_title("选择保存目录");
                if std::path::Path::new(dir).is_dir() {
                    dlg = dlg.set_directory(&*dir);
                }
                if let Some(p) = dlg.pick_folder() {
                    *dir = p.display().to_string();
                }
            }
            #[cfg(target_os = "linux")]
            if let Ok(out) = std::process::Command::new("/usr/bin/zenity")
                .args(["--file-selection", "--directory", "--title=选择保存目录"])
                .output()
                && out.status.success()
                && let Ok(path) = String::from_utf8(out.stdout)
            {
                *dir = path.trim_end_matches('\n').to_string();
            }
        }
    });
}
const MEDIA: [(&str, &str); 5] = [
    ("video", "视频"),
    ("photo", "图片"),
    ("audio", "音频"),
    ("document", "文档"),
    ("other", "其他"),
];
pub(super) fn kinds(ui: &mut Ui, label: &str, selected: &mut Vec<String>) {
    ui.horizontal_wrapped(|ui| {
        ui.add_sized([90., 30.], egui::Label::new(RichText::new(label).strong()));
        let all = MEDIA
            .iter()
            .all(|(key, _)| selected.iter().any(|x| x == key));
        if ui.selectable_label(all, "全部").clicked() {
            selected.clear();
            if !all {
                selected.extend(MEDIA.iter().map(|(key, _)| key.to_string()))
            }
        }
        for (key, title) in MEDIA {
            let on = selected.iter().any(|x| x == key);
            if ui.selectable_label(on, title).clicked() {
                if on {
                    selected.retain(|x| x != key)
                } else {
                    selected.push(key.into())
                }
            }
        }
    });
}

pub(super) fn style(ctx: &egui::Context, dark: bool) {
    let mut fonts = egui::FontDefinitions::default();
    #[cfg(windows)]
    let paths = ["msyh.ttc", "Deng.ttf", "simhei.ttf", "simsun.ttc"].map(|name| {
        std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()))
            .join("Fonts")
            .join(name)
    });
    #[cfg(target_os = "linux")]
    let paths = [
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
        "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
    ];
    if let Some(font) = paths.iter().find_map(|p| fs::read(p).ok()) {
        let mut data = egui::FontData::from_owned(font);
        #[cfg(target_os = "linux")]
        if std::path::Path::new(paths[0]).exists() {
            data.index = 2;
        }
        data.tweak.scale = 1.06;
        fonts.font_data.insert("Chinese".into(), data.into());
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .push("Chinese".into());
        }
    }
    ctx.set_fonts(fonts);
    colors(ctx, dark);
}
fn colors(ctx: &egui::Context, dark: bool) {
    ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    let rgb = Color32::from_rgb;
    let ink = if dark {
        rgb(224, 232, 247)
    } else {
        rgb(28, 43, 68)
    };
    let border = if dark {
        rgb(52, 65, 85)
    } else {
        rgb(219, 226, 238)
    };
    let card = if dark {
        rgb(28, 38, 55)
    } else {
        Color32::WHITE
    };
    let hover = if dark {
        rgb(44, 63, 98)
    } else {
        rgb(230, 239, 255)
    };
    v.panel_fill = if dark {
        rgb(18, 26, 40)
    } else {
        rgb(245, 247, 251)
    };
    v.window_fill = card;
    v.extreme_bg_color = card;
    v.faint_bg_color = if dark {
        rgb(35, 47, 67)
    } else {
        rgb(239, 244, 251)
    };
    v.widgets.noninteractive.bg_stroke = Stroke::new(1_f32, border);
    v.widgets.noninteractive.fg_stroke.color = ink;
    for widget in [
        &mut v.widgets.inactive,
        &mut v.widgets.active,
        &mut v.widgets.hovered,
        &mut v.widgets.open,
    ] {
        widget.weak_bg_fill = hover;
        widget.bg_stroke = Stroke::new(1_f32, border);
        widget.fg_stroke.color = ink;
        widget.corner_radius = egui::CornerRadius::same(7);
        widget.expansion = 0.;
    }
    v.widgets.inactive.weak_bg_fill = card;
    v.selection.bg_fill = if dark {
        rgb(39, 74, 130)
    } else {
        rgb(216, 231, 255)
    };
    v.selection.stroke = Stroke::new(1_f32, if dark { rgb(159, 200, 255) } else { BLUE });
    v.hyperlink_color = v.selection.stroke.color;
    v.window_corner_radius = egui::CornerRadius::same(12);
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = vec2(9., 9.);
        s.spacing.button_padding = vec2(12., 6.);
        s.spacing.interact_size.y = 33.;
        s.spacing.menu_margin = egui::Margin::same(8);
        s.spacing.window_margin = egui::Margin::same(16);
        s.spacing.text_edit_width = 240.;
        s.text_styles
            .insert(TextStyle::Body, FontId::proportional(15.));
        s.text_styles
            .insert(TextStyle::Button, FontId::proportional(15.));
        s.text_styles
            .insert(TextStyle::Small, FontId::proportional(13.));
        s.text_styles
            .insert(TextStyle::Heading, FontId::proportional(25.));
    });
}

fn brand(ui: &mut Ui, small: bool) {
    let logo = ui
        .ctx()
        .data_mut(|mem| mem.get_temp::<egui::TextureHandle>("app-logo".into()))
        .unwrap_or_else(|| {
            let tex = ui.ctx().load_texture(
                "logo",
                egui::ColorImage::from_rgba_unmultiplied([64, 64], &icon().rgba),
                Default::default(),
            );
            ui.ctx()
                .data_mut(|m| m.insert_temp("app-logo".into(), tex.clone()));
            tex
        });
    ui.horizontal(|ui| {
        ui.image((logo.id(), vec2(34., 34.)));
        if !small {
            ui.label(RichText::new(TITLE).size(17.).strong());
        }
    });
}

fn nav_icon(p: &egui::Painter, c: egui::Pos2, glyph: &str, color: Color32) {
    let pen = Stroke::new(1.65_f32, color);
    let path = |points: &[(f32, f32)]| {
        p.add(egui::Shape::line(
            points.iter().map(|&(x, y)| c + vec2(x, y)).collect(),
            pen,
        ));
    };
    let arc = |center: egui::Pos2, r: f32, a: f32, b: f32| {
        p.add(egui::Shape::line(
            (0..=24)
                .map(|i| center + egui::Vec2::angled(a + (b - a) * i as f32 / 24.) * r)
                .collect(),
            pen,
        ));
    };
    match glyph {
        "▦" => {
            p.rect_stroke(
                egui::Rect::from_center_size(c, vec2(17., 15.)),
                3.,
                pen,
                egui::StrokeKind::Middle,
            );
            path(&[(-8., 5.), (-3., 0.), (0., 3.), (4., -1.), (8., 3.)]);
            p.circle_filled(c + vec2(-3., -3.), 1.6, color);
        }
        "◉" => {
            p.circle_filled(c, 2.3, color);
            for radius in [5.6, 9.] {
                for angle in [0., std::f32::consts::PI] {
                    arc(c, radius, angle - 0.88, angle + 0.88);
                }
            }
        }
        "↓" => {
            path(&[(0., -9.), (0., 3.)]);
            path(&[(-5., -2.), (0., 3.), (5., -2.)]);
            path(&[(-8., 2.), (-8., 7.), (8., 7.), (8., 2.)]);
        }
        "＋" => {
            path(&[(-7., 0.), (7., 0.)]);
            path(&[(0., -7.), (0., 7.)]);
        }
        "⏻" => {
            arc(c, 8., -0.94, 4.08);
            path(&[(0., -10.), (0., 0.)]);
        }
        "☾" => {
            arc(c, 8., -1.42, 0.19 - std::f32::consts::TAU);
            arc(c + vec2(6., -6.), 7., 3.5, 1.26);
        }
        "☀" | "⚙" => {
            p.circle_stroke(c, if glyph == "☀" { 4. } else { 6.5 }, pen);
            if glyph == "⚙" {
                p.circle_stroke(c, 2.3, pen);
            }
            for i in 0..8 {
                let v = egui::Vec2::angled(std::f32::consts::FRAC_PI_4 * i as f32);
                p.line_segment([c + v * 6.5, c + v * 9.], pen);
            }
        }
        _ => {
            let dir = if glyph == "«" { 1. } else { -1. };
            for dx in [-3., 3.] {
                path(&[
                    (dx + dir * 2.5, -5.),
                    (dx - dir * 2.5, 0.),
                    (dx + dir * 2.5, 5.),
                ]);
            }
        }
    }
}
fn nav(ui: &mut Ui, title: &str, glyph: &str, selected: bool, small: bool, danger: bool) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 42.), Sense::click());
    let v = ui.visuals();
    let color = if danger {
        Color32::from_rgb(210, 63, 75)
    } else if selected {
        v.hyperlink_color
    } else {
        v.text_color()
    };
    let p = ui.painter();
    if selected || r.hovered() || r.has_focus() {
        p.rect_filled(
            rect,
            9.,
            if selected {
                v.selection.bg_fill
            } else {
                v.faint_bg_color
            },
        );
    }
    let center = egui::pos2(
        if small {
            rect.center().x
        } else {
            rect.left() + 22.
        },
        rect.center().y,
    );
    nav_icon(p, center, glyph, color);
    if !small {
        p.text(
            rect.left_center() + vec2(46., 0.),
            egui::Align2::LEFT_CENTER,
            title,
            FontId::proportional(16.),
            color,
        );
    }
    r.on_hover_text(title).clicked()
}

impl Desktop {
    fn page(&mut self, p: Page) {
        if self.spaces.page == Page::Library && p != Page::Library {
            self.spaces.library.background();
        }
        self.spaces.page = p;
    }
    fn sidebar(&mut self, ctx: &egui::Context) {
        let narrow = ctx.content_rect().width() < 1000.;
        let small = self.compact || narrow;
        let card = ctx.style().visuals.window_fill;
        egui::SidePanel::left("nav")
            .resizable(false)
            .exact_width(if small { 68. } else { 211. })
            .frame(Frame::new().fill(card).inner_margin(12))
            .show(ctx, |ui| {
                ui.add_space(12.);
                ui.horizontal(|ui| {
                    ui.add_space(4.);
                    brand(ui, small);
                });
                ui.add_space(24.);
                for (p, title, mark) in [
                    (Page::Library, "资源库", "▦"),
                    (Page::Tasks, "下载任务", "↓"),
                    (Page::Rules, "自动订阅", "◉"),
                    (Page::Download, "新建下载", "＋"),
                ] {
                    if nav(ui, title, mark, self.spaces.page == p, small, false) {
                        self.page(p);
                    }
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    if !small {
                        ui.add_space(6.);
                        ui.weak(if self.api.status["online"] == true {
                            "●  已连接"
                        } else {
                            "○  等待连接"
                        });
                        ui.add(
                            egui::Label::new(
                                RichText::new(
                                    self.api.status["displayName"]
                                        .as_str()
                                        .unwrap_or("Telegram"),
                                )
                                .strong(),
                            )
                            .truncate(),
                        );
                        ui.add_space(5.);
                    }
                    ui.separator();
                    if !narrow
                        && nav(
                            ui,
                            if small {
                                "展开侧栏"
                            } else {
                                "收起侧栏"
                            },
                            if small { "»" } else { "«" },
                            false,
                            small,
                            false,
                        )
                    {
                        self.compact = !self.compact;
                        let _ = self
                            .api
                            .core
                            .db
                            .write("_", |tx| tx.put("config", "compactSidebar", &self.compact));
                    }
                    if nav(
                        ui,
                        if self.dark {
                            "浅色模式"
                        } else {
                            "深色模式"
                        },
                        if self.dark { "☀" } else { "☾" },
                        false,
                        small,
                        false,
                    ) {
                        self.theme(ctx);
                    }
                    if nav(
                        ui,
                        "设置",
                        "⚙",
                        self.spaces.page == Page::Settings,
                        small,
                        false,
                    ) {
                        self.page(Page::Settings);
                    }
                    if nav(ui, "退出应用", "⏻", false, small, true) {
                        self.quit = tray::confirm_exit();
                    }
                });
            });
    }
    fn theme(&mut self, ctx: &egui::Context) {
        self.dark = !self.dark;
        colors(ctx, self.dark);
        let _ = self
            .api
            .core
            .db
            .write("_", |tx| tx.put("config", "nativeDark", &self.dark));
    }
    fn pending(&mut self, ui: &mut Ui) {
        let api = &mut self.api;
        if let Some(result) = api.take("desk.lookup") {
            match result {
                Ok(v) if v["deliveryId"].is_string() => {
                    api.send(
                        "desk.ack",
                        json!({"action":"acknowledge","operationId":v["deliveryId"]}),
                    );
                }
                Ok(_) => api.notify("未找到这次提交，请刷新后重试。"),
                Err(e) => api.notify(e),
            }
        }
        if let Some(result) = api.take("desk.ack") {
            match result {
                Ok(v) => {
                    if let Some(id) = v["id"].as_str() {
                        if v["rule"] == true {
                            api.show_rule(id)
                        } else {
                            api.jump = Some(Jump::Task(id.into()))
                        }
                    } else {
                        api.notify("这次提交未创建记录。")
                    }
                    api.status["pendingWrite"] = Value::Null;
                    self.next_status = Instant::now();
                }
                Err(e) => api.notify(e),
            }
        }
        if let Some(id) = api.status["pendingWrite"]["operationId"]
            .as_str()
            .map(str::to_owned)
        {
            ui.horizontal(|ui| {
                ui.label("上一次创建结果尚未确认");
                if ui
                    .add_enabled(
                        !api.busy("desk.ack") && !api.busy("desk.lookup"),
                        egui::Button::new("核对上次提交"),
                    )
                    .clicked()
                {
                    api.send(
                        "desk.lookup",
                        json!({"action":"lookup","operationId":id,"trackResult":true}),
                    );
                }
            });
        }
    }
    pub(super) fn render(&mut self, ctx: &egui::Context) {
        let logged = self.verified && self.api.status["authorized"] == true;
        if logged {
            if let Some(jump) = self.api.jump.take() {
                match jump {
                    Jump::Rule(id) => {
                        self.spaces.rules.select(&id);
                        self.page(Page::Rules);
                    }
                    Jump::Tasks => {
                        self.spaces.tasks = Default::default();
                        self.page(Page::Tasks);
                    }
                    Jump::Batches(id, name) => {
                        self.spaces.tasks.for_rule(&id, &name);
                        self.page(Page::Tasks);
                    }
                    Jump::Task(id) => {
                        self.spaces.tasks.inspect(&id);
                        self.page(Page::Tasks);
                    }
                    Jump::Resume(id) => {
                        self.spaces.download.resume_scan(&id);
                        self.page(Page::Download);
                    }
                }
            }
            self.sidebar(ctx);
            if self.spaces.page != Page::Library {
                self.spaces.library.poll(&mut self.api);
            }
            if self.spaces.page != Page::Download {
                self.spaces.download.poll(&mut self.api);
            }
            if self.spaces.page != Page::Rules {
                self.spaces.rules.poll(&mut self.api);
            }
        }
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(ctx.style().visuals.panel_fill)
                    .inner_margin(24),
            )
            .show(ctx, |ui| {
                if !self.verified {
                    ui.centered_and_justified(|ui| ui.spinner());
                } else if !logged {
                    ui.horizontal(|ui| {
                        brand(ui, false);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("退出应用").clicked() {
                                self.quit = tray::confirm_exit();
                            }
                            if ui
                                .button(if self.dark {
                                    "浅色模式"
                                } else {
                                    "深色模式"
                                })
                                .clicked()
                            {
                                self.theme(ctx);
                            }
                        });
                    });
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.vertical_centered(|ui| {
                                ui.add_space(((ctx.content_rect().height() - 640.) / 2.).max(18.));
                                let width = ui.available_width().min(508.);
                                Frame::new()
                                    .fill(ui.visuals().window_fill)
                                    .corner_radius(16)
                                    .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
                                    .inner_margin(30)
                                    .show(ui, |ui| {
                                        ui.set_width(width - 60.);
                                        ui.with_layout(
                                            egui::Layout::top_down(egui::Align::Min),
                                            |ui| {
                                                self.spaces.account.connection(ui, &mut self.api);
                                            },
                                        );
                                    });
                                ui.add_space(10.);
                                ui.weak(format!(
                                    "v{}   ·   {}",
                                    env!("CARGO_PKG_VERSION"),
                                    if self.tray {
                                        "关闭窗口后在托盘继续运行"
                                    } else {
                                        "托盘不可用，关窗时将询问是否退出"
                                    }
                                ));
                            });
                        });
                } else {
                    if let Some(error) = self.api.status["backgroundError"]
                        .as_str()
                        .filter(|e| !e.is_empty())
                    {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                    self.pending(ui);
                    let w = &mut self.spaces;
                    ui.push_id(w.page as u8, |ui| match w.page {
                        Page::Library => w.library.ui(ui, &mut self.api),
                        Page::Tasks => w.tasks.ui(ui, &mut self.api),
                        Page::Rules => w.rules.ui(ui, &mut self.api),
                        Page::Download => w.download.ui(ui, &mut self.api),
                        Page::Settings => w.account.settings(ui, &mut self.api),
                    });
                }
            });
        if let Some((s, end)) = &self.api.toast
            && *end > Instant::now()
        {
            egui::Area::new("notice".into())
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_BOTTOM, [0., -28.])
                .show(ctx, |ui| {
                    Frame::new()
                        .fill(Color32::from_rgb(28, 48, 75))
                        .corner_radius(10)
                        .inner_margin(14)
                        .show(ui, |ui| {
                            ui.set_max_width(580.);
                            ui.colored_label(Color32::WHITE, s);
                        });
                });
            ctx.request_repaint_after(
                end.saturating_duration_since(Instant::now())
                    .min(Duration::from_secs(5)),
            );
        }
    }
}
