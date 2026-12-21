use super::super::{bytes, date, directory, kinds};
use super::{
    Api, Download, Request, Step,
    model::{History, Source, rows},
};
use crate::app::{matches as search, text};
use egui::{self, Button, Color32, Frame, Label, RichText, ScrollArea, TextEdit, Ui};
use std::{collections::HashSet, time::Duration};

fn primary(ui: &mut Ui, enabled: bool, label: impl Into<String>) -> bool {
    let title = RichText::new(label.into()).strong().color(Color32::WHITE);
    ui.add_enabled(
        enabled,
        Button::new(title)
            .fill(Color32::from_rgb(38, 98, 218))
            .min_size(egui::vec2(110., 36.)),
    )
    .clicked()
}

fn card(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    Frame::group(ui.style())
        .fill(ui.visuals().window_fill())
        .inner_margin(16)
        .corner_radius(12)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            contents(ui)
        });
}

fn input(ui: &mut Ui, value: &mut String, hint: &str) {
    ui.add(
        TextEdit::singleline(value)
            .hint_text(hint)
            .desired_width(f32::INFINITY),
    );
}

fn destination(ui: &mut Ui, form: &mut super::model::Form) {
    ui.strong("保存位置");
    directory(ui, &mut form.dir);
    ui.horizontal_wrapped(|ui| {
        ui.weak("重复文件");
        ui.radio_value(&mut form.dup, "skip".to_owned(), "跳过已下载的文件");
        ui.radio_value(&mut form.dup, "keep".to_owned(), "重复文件另存");
    });
}

fn kind_name(kind: &str) -> &'static str {
    match kind {
        "video" => "视频",
        "photo" => "图片",
        "audio" => "音频",
        "document" => "文档",
        _ => "其他",
    }
}

// Draw only the visible rows. Selecting filtered results keeps all checkmarks
// outside the current search and never affects unloaded Telegram pages.
fn checklist(
    ui: &mut Ui,
    salt: &str,
    items: &[&serde_json::Value],
    chosen: &mut HashSet<String>,
    posts: bool,
) -> bool {
    let mut changed = false;
    let mut all = !items.is_empty() && items.iter().all(|m| chosen.contains(text(m, "id")));
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(
                !items.is_empty(),
                egui::Checkbox::new(&mut all, format!("全选当前结果（{}）", items.len())),
            )
            .changed()
        {
            for m in items {
                if all {
                    chosen.insert(text(m, "id").to_owned());
                } else {
                    chosen.remove(text(m, "id"));
                }
            }
            changed = true;
        }
        if !chosen.is_empty() && ui.link("清空所有选择").clicked() {
            chosen.clear();
            changed = true;
        }
    });
    ui.separator();
    if items.is_empty() {
        ui.weak(if posts {
            "当前范围内没有匹配的帖子。"
        } else {
            "当前没有匹配的文件。"
        });
        return changed;
    }
    ScrollArea::vertical()
        .id_salt(salt)
        .max_height(356.)
        .auto_shrink([false, true])
        .show_rows(ui, 36., items.len(), |ui, visible| {
            for index in visible {
                let item = items[index];
                let key = text(item, "id");
                let title = text(item, if posts { "title" } else { "name" });
                let width = ui.available_width();
                let mut on = chosen.contains(key);
                ui.push_id(key, |ui| {
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut on, "").changed() {
                            changed = true
                        }
                        let details = if posts {
                            let status = if item["complete"] == true {
                                ""
                            } else {
                                " · 未读全"
                            };
                            format!(
                                "{} 项附件{}   {}",
                                rows(&item["main"]).len(),
                                status,
                                date(item["date"].as_i64().unwrap_or_default())
                            )
                        } else {
                            let zone = match text(item, "zone") {
                                "comment" => "评论",
                                "bot" => "回复",
                                _ => "主帖",
                            };
                            format!(
                                "{zone}{}    {}",
                                kind_name(text(item, "kind")),
                                bytes(item["size"].as_u64().unwrap_or_default())
                            )
                        };
                        let w = if posts { 224. } else { 177. };
                        let response = ui.add_sized(
                            [(width - w - 46.).max(66.), 34.],
                            Label::new(title.replace(['\r', '\n'], " "))
                                .truncate()
                                .halign(egui::Align::Min)
                                .sense(egui::Sense::click()),
                        );
                        if response.on_hover_text(title).clicked() {
                            on = !on;
                            changed = true;
                        }
                        ui.add(Label::new(RichText::new(details).weak().size(13.)).truncate());
                    });
                });
                if on && !chosen.contains(key) {
                    chosen.insert(key.to_owned());
                } else if !on {
                    chosen.remove(key);
                }
            }
        });
    changed
}

impl Download {
    pub(in crate::gui) fn ui(&mut self, ui: &mut Ui, api: &mut Api) {
        if ui.input(|i| !i.focused || i.viewport().minimized == Some(true)) {
            self.bot.auto = false;
        }
        self.advance(api);
        if !self.initialized {
            let prefs = &api.status["prefs"];
            self.scan.form.dir = text(prefs, "dir").to_owned();
            if prefs["dup"] == "keep" {
                self.scan.form.dup = "keep".into();
            }
            self.initialized = true;
        }
        let step = self.step;
        ui.horizontal_wrapped(|ui| {
            ui.heading("新建下载");
            ui.add_space(10.);
            for (page, label) in [
                (Step::Source, "选择来源"),
                (Step::Posts, "选择主帖"),
                (Step::Files, "选择文件"),
                (Step::Confirm, "确认下载"),
            ] {
                if page == Step::Posts && self.scan.form.kind != Source::Channel {
                    continue;
                }
                if page != Step::Source {
                    ui.weak("›");
                }
                if step == page {
                    ui.colored_label(ui.visuals().hyperlink_color, RichText::new(label).strong());
                } else {
                    ui.weak(label);
                }
            }
        });
        ui.add_space(6.);
        if self.dirty.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(380));
        }
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        }
        if !self.notice.is_empty() {
            ui.weak(&self.notice);
        }
        if self.save_failed && self.active.is_none() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(ui.visuals().warn_fg_color, "本次选帖修改尚未保存。");
                if ui.button("重试保存").clicked() {
                    self.error.clear();
                    self.continue_after_save(api, None);
                } else if ui.button("放弃未保存的修改并返回来源").clicked() {
                    self.dirty = None;
                    self.save_failed = false;
                    self.scan_id.clear();
                    self.back_to_source(api);
                }
            });
            return;
        }
        if let Some(request) = self.active {
            self.busy_line(ui, request);
        } else if !self.operation.is_empty() {
            if ui.button("查询创建结果").clicked() {
                self.issue(api, Request::Lookup);
            }
            return;
        }
        ScrollArea::vertical()
            .id_salt(("dl.body", step))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_enabled_ui(self.active.is_none(), |ui| match step {
                    Step::Source => self.source_ui(ui, api),
                    Step::Posts => self.posts_ui(ui, api),
                    Step::Files => self.files_ui(ui, api),
                    Step::Confirm => self.confirm_ui(ui, api),
                    Step::Restore => {
                        if self.active.is_none() {
                            ui.horizontal_wrapped(|ui| {
                                if ui.button("返回新建下载").clicked() {
                                    *self = Self::default();
                                } else if ui.button("重新核对原频道").clicked() {
                                    self.restore_id = Some(self.scan_id.clone());
                                } else if self.blocked_post.is_some()
                                    && ui.button("跳过此帖，继续核对").clicked()
                                {
                                    self.skip_unverified(api);
                                }
                            });
                        }
                    }
                });
            });
    }

    fn busy_line(&mut self, ui: &mut Ui, request: Request) {
        ui.horizontal_wrapped(|ui| {
            ui.spinner();
            ui.label(match request {
                Request::Save => "正在保存选帖进度",
                Request::History | Request::Post => "正在读取主帖",
                Request::Replies(_) => "正在读取评论区媒体",
                Request::CheckDir => "正在检查保存位置和重复文件",
                Request::Create | Request::Acknowledge | Request::Forget => "正在确认下载任务",
                Request::Lookup => "正在核对创建结果",
                Request::Bot(_) => "正在读取机器人回复",
                Request::Channels => "正在读取频道列表",
                Request::Resolve => "正在核对频道",
                _ => "正在核对已选主帖和原文件",
            });
            if self.bot.auto && ui.button("停止自动翻页").clicked() {
                self.bot.auto = false;
            }
            if (self.step == Step::Restore
                || matches!(request, Request::History | Request::Replies(_))
                || matches!(
                    self.after_save,
                    Some(Request::History | Request::Replies(_))
                ))
                && ui
                    .add_enabled(
                        !self.stopping,
                        Button::new(if self.stopping {
                            "正在停止"
                        } else {
                            "读完当前页后停止"
                        }),
                    )
                    .clicked()
            {
                self.stopping = true;
            }
        });
    }

    fn source_ui(&mut self, ui: &mut Ui, api: &mut Api) {
        card(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong("下载来源");
                for (kind, label) in [
                    (Source::Post, "主帖链接"),
                    (Source::Channel, "频道选帖"),
                    (Source::Bot, "机器人回复"),
                ] {
                    if ui
                        .selectable_value(&mut self.scan.form.kind, kind, label)
                        .changed()
                    {
                        self.scan.form.source.clear();
                        self.bot = Default::default();
                        self.choose_channel = false;
                        self.error.clear();
                    }
                }
            });
            match self.scan.form.kind {
                Source::Post => {
                    input(
                        ui,
                        &mut self.scan.form.source,
                        "粘贴主帖链接，例如 https://t.me/频道名/消息编号",
                    );
                    ui.weak("只读取这一条主帖和你选择的评论媒体。");
                }
                Source::Channel => self.channel_ui(ui, api),
                Source::Bot => {
                    ui.weak("先在 Telegram 打开资源。读取当前回复不会向机器人发送口令。");
                    ui.add(
                        TextEdit::singleline(&mut self.scan.form.source)
                            .password(true)
                            .hint_text("@机器人、私聊 ID 或原资源链接")
                            .desired_width(f32::INFINITY),
                    );
                    if !self.scan.form.source.contains("?start=") {
                        ui.add(
                            TextEdit::singleline(&mut self.bot.recovery)
                                .password(true)
                                .hint_text("原资源口令或 start 链接（选填，供失效后恢复）")
                                .desired_width(f32::INFINITY),
                        );
                    }
                    if !self.bot.entry(&self.scan.form).is_empty() {
                        ui.weak("原资源入口会随任务加密保存。");
                    }
                }
            }
        });
        card(ui, |ui| {
            let form = &mut self.scan.form;
            if form.kind != Source::Bot {
                kinds(ui, "主帖附件", &mut form.main);
                kinds(ui, "评论区媒体", &mut form.comments);
                ui.weak("可多选。整行留空会跳过这部分。");
            } else {
                kinds(ui, "文件类型", &mut form.comments);
            }
            ui.separator();
            destination(ui, form);
        });
        let label = match self.scan.form.kind {
            Source::Channel => "读取频道主帖",
            Source::Post => "预览并选文件",
            Source::Bot => "读取当前回复",
        };
        if primary(ui, true, label)
            && let Err(e) = self.begin(api)
        {
            self.error = e.to_string();
        }
    }

    fn channel_ui(&mut self, ui: &mut Ui, api: &mut Api) {
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 124.).max(120.);
            let source = &mut self.scan.form.source;
            let input = ui.add(
                TextEdit::singleline(source)
                    .desired_width(width)
                    .hint_text("输入频道链接、@用户名或 ID"),
            );
            if input.changed() {
                self.choose_channel = !rows(&self.channels["items"]).is_empty();
            }
            if ui
                .button(if self.channels.is_null() {
                    "选择频道"
                } else {
                    "刷新频道"
                })
                .clicked()
            {
                self.error.clear();
                self.issue(api, Request::Channels);
            }
        });
        let form = &mut self.scan.form;
        if self.choose_channel {
            let needle = form.source.trim().trim_start_matches('@').to_lowercase();
            let channels = rows(&self.channels["items"]);
            let full = channels.iter().any(|c| text(c, "id") == needle);
            let shown: Vec<_> = channels
                .iter()
                .filter(|c| {
                    full || ["title", "username", "id"]
                        .iter()
                        .any(|key| text(c, key).to_lowercase().contains(&needle))
                })
                .collect();
            if shown.is_empty() {
                ui.weak("没有匹配的频道。可清空输入框查看其他频道。");
            }
            ScrollArea::vertical()
                .id_salt("dl.channels")
                .max_height(178.)
                .show_rows(ui, 34., shown.len(), |ui, visible| {
                    for c in &shown[visible] {
                        let label = format!("{}   {}", text(c, "title"), text(c, "id"));
                        if ui
                            .add(Button::selectable(form.source == text(c, "id"), label).truncate())
                            .clicked()
                        {
                            form.source = text(c, "id").to_owned();
                            self.choose_channel = false;
                        }
                    }
                });
            if ui.link("收起频道").clicked() {
                self.choose_channel = false;
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.weak("读取范围");
            for (key, label) in [
                ("month", "最近 30 天"),
                ("all", "全部历史"),
                ("new", "指定日期"),
            ] {
                ui.selectable_value(&mut form.range, key.to_owned(), label);
            }
        });
        if form.range == "new" {
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    TextEdit::singleline(&mut form.from)
                        .hint_text("开始 YYYY-MM-DD")
                        .desired_width(145.),
                );
                ui.label("至");
                ui.add(
                    TextEdit::singleline(&mut form.to)
                        .hint_text("结束 YYYY-MM-DD")
                        .desired_width(145.),
                );
                ui.weak("北京时间，含首尾日");
            });
        }
        input(
            ui,
            &mut form.filter,
            "主帖标签或关键词（选填），如 #旅行 海边，需同时满足",
        );
    }

    pub(super) fn back_to_source(&mut self, api: &mut Api) {
        if self.channel_scan() {
            if self.dirty.is_some() {
                self.new_source_after_save = true;
                self.continue_after_save(api, None);
                return;
            }
            api.notify("可在下载任务中继续已保存的选帖进度。");
        }
        let form = std::mem::take(&mut self.scan.form);
        let recovery = std::mem::take(&mut self.bot.recovery);
        *self = Self {
            initialized: true,
            ..Self::default()
        };
        self.scan.form = form;
        self.bot.recovery = recovery;
    }

    fn posts_ui(&mut self, ui: &mut Ui, api: &mut Api) {
        let count = self.scan.read.selected.len();
        ui.horizontal_wrapped(|ui| {
            if ui.button("返回来源").clicked() {
                self.back_to_source(api);
            }
            ui.strong(self.source_title());
            ui.weak(format!(
                "已读 {} 帖   已选 {} 帖",
                self.scan.read.posts.len(),
                count
            ));
        });
        if self.step != Step::Posts {
            return;
        }
        card(ui, |ui| {
            input(ui, &mut self.filter, "在已读取的主帖中搜索");
            let History {
                posts, selected, ..
            } = &mut self.scan.read;
            let q = self.filter.trim();
            let matching: Vec<_> = posts
                .iter()
                .filter(|p| {
                    self.bounds.accepts(p, &self.scan.form.filter)
                        && (q.is_empty()
                            || search(text(p, "title"), q)
                            || search(text(p, "text"), q))
                })
                .collect();
            if checklist(ui, "dl.posts", &matching, selected, true) {
                self.scan.retain_selection();
                self.mark_dirty();
            }
        });
        ui.horizontal_wrapped(|ui| {
            if self.scan.read.done {
                ui.weak("已读完当前范围");
            } else {
                for (all, label) in [(false, "再读一页"), (true, "读完当前范围")] {
                    if ui.button(label).clicked() {
                        self.error.clear();
                        self.notice.clear();
                        self.read_all = all;
                        self.resume_read = true;
                        self.stopping = false;
                        self.continue_after_save(api, Some(Request::History));
                    }
                }
            }
            let n = self.scan.read.selected.len();
            if primary(ui, n > 0, format!("准备所选 {n} 帖的文件")) {
                self.prepare(api, false);
            }
        });
    }

    fn files_ui(&mut self, ui: &mut Ui, api: &mut Api) {
        ui.horizontal_wrapped(|ui| {
            if self.scan.form.kind == Source::Channel {
                if ui.button("返回选帖").clicked() {
                    self.step = Step::Posts;
                    self.filter.clear();
                    self.error.clear();
                }
            } else if ui.button("返回来源").clicked() {
                self.back_to_source(api);
            }
            ui.add(Label::new(RichText::new(self.task_title()).strong()).truncate());
        });
        if self.step != Step::Files {
            return;
        }
        if self.scan.form.kind == Source::Bot {
            self.bot_ui(ui, api);
        } else {
            if self.scan.read.wanted().any(|p| p["complete"] != true) {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "部分附件或相册尚未读全，本次只列出已确认的文件。",
                );
            }
            if self.scan.next_reply(0).is_some() {
                ui.horizontal_wrapped(|ui| {
                    ui.weak("还有未读评论。新增文件需自行勾选。");
                    if ui.button("再读一页评论").clicked() {
                        self.prepare(api, false);
                    }
                    if ui.button("读完所选主帖的评论").clicked() {
                        self.prepare(api, true);
                    }
                });
            }
        }
        card(ui, |ui| {
            input(ui, &mut self.filter, "搜索已读取的文件名");
            let mut selected = std::mem::take(&mut self.scan.prepared.selected);
            let mut items = self.scan.media(&self.bot.files);
            if !self.filter.trim().is_empty() {
                items.retain(|m| search(text(m, "name"), &self.filter));
            }
            let changed = ui
                .add_enabled_ui(!self.bot.waiting(), |ui| {
                    checklist(ui, "dl.files", &items, &mut selected, false)
                })
                .inner;
            self.scan.prepared.selected = selected;
            if changed {
                self.mark_dirty();
            }
        });
        let dir = self.scan.form.dir.clone();
        let dup = self.scan.form.dup.clone();
        card(ui, |ui| destination(ui, &mut self.scan.form));
        if dir != self.scan.form.dir || dup != self.scan.form.dup {
            self.mark_dirty();
        }
        let selected = self.selected();
        let total = selected.iter().fold(0u64, |sum, m| {
            sum.saturating_add(m["size"].as_u64().unwrap_or_default())
        });
        let count = selected.len();
        ui.horizontal_wrapped(|ui| {
            let can_submit = count > 0
                && !self.bot.confirm
                && !self.bot.waiting()
                && !self.bot.auto
                && self.active.is_none();
            if primary(ui, can_submit, "核对下载") {
                if self.scan.form.dir.trim().is_empty() {
                    self.error = "请先选择本地保存目录。".into();
                } else {
                    self.error.clear();
                    self.notice.clear();
                    self.continue_after_save(api, Some(Request::CheckDir));
                }
            }
            ui.strong(format!("已选 {count} 项   {}", bytes(total)));
        });
    }

    fn confirm_ui(&mut self, ui: &mut Ui, api: &mut Api) {
        let e = &self.estimate["estimate"];
        let value = |k: &str| e[k].as_u64().unwrap_or_default();
        card(ui, |ui| {
            ui.strong(self.task_title());
            ui.label(format!("保存到 {}", self.scan.form.dir.trim()));
            ui.weak(if self.scan.form.dup == "skip" {
                "跳过已下载的文件"
            } else {
                "重复文件另存"
            });
            ui.separator();
            ui.label(
                RichText::new(format!(
                    "预计新下载 {} 项   {}",
                    value("count"),
                    bytes(value("bytes"))
                ))
                .size(20.)
                .strong(),
            );
            ui.label(format!(
                "已选 {} 项    已排队 {} 项    已下载 {} 项    本次重复 {} 项",
                self.scan.prepared.selected.len(),
                value("queued"),
                value("known"),
                value("within")
            ));
            ui.weak(format!(
                "保存盘可用空间 {}",
                bytes(self.estimate["freeBytes"].as_u64().unwrap_or_default())
            ));
            if self.estimate["exists"] != true {
                ui.weak("首次保存时将创建目录。");
            }
            if self.estimate["nonEmpty"] == true {
                ui.weak("目录已有文件。同名文件会自动编号，已有文件不会被覆盖。");
            }
            if self.partial() {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "还有未读或未确认的内容，仅下载目前勾选的文件。",
                );
            }
            for (key, label) in [("targetShort", "保存盘"), ("cacheShort", "缓存盘")] {
                if value(key) > 0 {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        format!(
                            "{label}预计还差 {}。空间不足时任务将等待。",
                            bytes(value(key))
                        ),
                    );
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("返回选文件").clicked() {
                self.step = Step::Files;
                self.error.clear();
            }
            if primary(ui, true, "确认加入下载队列") {
                self.operation = uuid::Uuid::new_v4().to_string();
                self.error.clear();
                self.issue(api, Request::Create);
            }
        });
    }
}
