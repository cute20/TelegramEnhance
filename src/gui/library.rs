//! Native, browse-only library. Navigation, channel scans and image work are
//! independent, so a slow Telegram preview never blocks the desktop event loop.
mod collect;
mod links;
mod pictures;

use super::{Api, bytes, date};
use collect::Collector;
use egui::{self, Button, ComboBox, Key, Label, RichText, ScrollArea, Ui, vec2};
pub(super) use links::telegram;
use pictures::{Pictures, badge};
use serde_json::{Value as V, json};
use std::time::{Duration, Instant};

const PAGE: usize = 24;
const KINDS: [(&str, &str); 6] = [
    ("", "全部"),
    ("photo", "图片"),
    ("video", "视频"),
    ("audio", "音频"),
    ("document", "文档"),
    ("other", "其他"),
];
const ORDER: [(&str, &str); 3] = [
    ("newest", "最新发布"),
    ("oldest", "最早发布"),
    ("most", "媒体最多"),
];
const POST: &str = "lib.post";
const LIST: &str = "lib.list";

fn arr(data: &V) -> &[V] {
    data.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn text<'a>(data: &'a V, field: &str) -> &'a str {
    data[field].as_str().unwrap_or_default()
}
fn n(data: &V, field: &str) -> usize {
    data[field].as_u64().unwrap_or_default() as usize
}
fn when(data: &V) -> String {
    date(data["date"].as_i64().unwrap_or_default())
}
fn kind_label(file: &V) -> &'static str {
    KINDS
        .iter()
        .find(|(k, _)| *k == text(file, "kind"))
        .map_or("附件", |(_, label)| *label)
}

fn primary(ui: &mut Ui, label: impl Into<String>) -> egui::Response {
    ui.add(
        Button::new(
            RichText::new(label.into())
                .color(egui::Color32::WHITE)
                .strong(),
        )
        .fill(egui::Color32::from_rgb(36, 98, 215))
        .min_size(vec2(0., 35.))
        .corner_radius(8.),
    )
}

fn pager(ui: &mut Ui, offset: &mut usize, count: usize) -> bool {
    if count <= PAGE {
        return false;
    }
    let before = *offset;
    ui.horizontal(|ui| {
        if ui.add_enabled(before > 0, Button::new("上一页")).clicked() {
            *offset = before.saturating_sub(PAGE);
        }
        ui.weak(format!("{} / {}", before / PAGE + 1, count.div_ceil(PAGE)));
        if ui
            .add_enabled(before + PAGE < count, Button::new("下一页"))
            .clicked()
        {
            *offset = before + PAGE;
        }
    });
    *offset != before
}

fn choose_kind(ui: &mut Ui, kind: &mut usize) {
    for (i, (_, name)) in KINDS.iter().enumerate() {
        ui.selectable_value(kind, i, *name);
    }
}

#[derive(Clone, Default, PartialEq)]
struct Filter {
    query: String,
    tags: Vec<String>,
    channel: String,
    unseen: bool,
    kind: usize,
    order: usize,
}

impl Filter {
    fn page(&self, offset: usize, limit: usize) -> V {
        json!({"action":"library","browseOnly":true, "q":self.query.trim(),
            "kind":KINDS[self.kind].0,"chatId":self.channel,"sort":ORDER[self.order].0,
            "tags":self.tags,"filter":if self.unseen{"new"}else{"all"},"offset":offset,"limit":limit})
    }
    fn toggle(&mut self, tag: &str) {
        if let Some(i) = self.tags.iter().position(|x| x.eq_ignore_ascii_case(tag)) {
            self.tags.remove(i);
        } else {
            self.tags.push(tag.to_owned());
        }
    }
    fn tools(&mut self, ui: &mut Ui, channels: &[V], view: &mut usize) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding.x = 8.;
            ui.spacing_mut().item_spacing.x = 6.;
            choose_kind(ui, &mut self.kind);
            ui.separator();
            let name = channels
                .iter()
                .find(|c| c["id"] == self.channel)
                .map_or("全部频道", |c| text(c, "title"));
            ComboBox::from_id_salt("频道")
                .selected_text(name)
                .width(142.)
                .truncate()
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.channel, String::new(), "全部频道");
                    for c in channels {
                        ui.selectable_value(
                            &mut self.channel,
                            text(c, "id").to_owned(),
                            text(c, "title"),
                        );
                    }
                });
            ComboBox::from_id_salt("排序")
                .selected_text(ORDER[self.order].1)
                .width(105.)
                .show_ui(ui, |ui| {
                    for (i, (_, label)) in ORDER.iter().enumerate() {
                        ui.selectable_value(&mut self.order, i, *label);
                    }
                });
            ui.checkbox(&mut self.unseen, "有新增媒体")
                .on_hover_text("只看本机已发现新增附件或评论媒体的帖子");
            ui.separator();
            for (i, label) in ["卡片", "大图", "列表"].iter().enumerate() {
                ui.selectable_value(view, i, *label);
            }
        });
        if self != &Self::default() {
            ui.horizontal_wrapped(|ui| {
                self.tags
                    .retain(|tag| !ui.button(format!("{tag}  ×")).clicked());
                if ui.link("清除筛选").clicked() {
                    *self = Self::default();
                }
            });
        }
    }
}

#[derive(Default)]
pub(super) struct Library {
    filter: Filter,
    offset: usize,
    view: usize,
    data: V,
    next_read: Option<Instant>,
    requested: Option<(Filter, usize)>,
    pictures: Pictures,
    detail: Option<Detail>,
    pending: Option<Request>,
    confirm: Option<(String, V)>,
    collect: Collector,
    error: String,
}

enum Request {
    Detail,
    Cover(usize, String),
    Adjacent { start: usize, back: bool },
    Jump(usize, bool),
    Sync,
    Seen,
    Forget,
    Clear,
}

#[derive(Default)]
struct Detail {
    post: V,
    kind: usize,
    zone: usize,
    offset: usize,
    // Gallery previews may cross posts. File previews stay within this post.
    feed: Option<usize>,
    viewer: Option<usize>,
    zoom: bool,
}

fn read_post(id: &V) -> V {
    json!({"action":"libraryPost","id":id,"browseOnly":true})
}

impl Library {
    pub(super) fn background(&mut self) {
        self.pictures = Pictures::default();
        self.data = V::Null;
        self.next_read = None;
    }

    // While the window is absent the Rust event loop still processes scan
    // receipts. No thumbnail response or decoder can retain a hidden canvas.
    pub(super) fn poll(&mut self, api: &mut Api) {
        self.background();
        Pictures::discard_replies(api);
        api.take(LIST);
        self.receive(api);
        self.collect.poll(api);
    }

    fn request(&mut self, api: &mut Api, op: Request, input: V) {
        if api.send(POST, input) {
            self.pending = Some(op);
        }
    }

    fn list(&mut self, ui: &mut Ui, api: &mut Api) {
        if let Some(reply) = api.take(LIST)
            && self
                .requested
                .take()
                .is_some_and(|(f, o)| f == self.filter && o == self.offset)
        {
            match reply {
                Ok(page) => {
                    self.error.clear();
                    if self.offset > 0 && self.offset >= n(&page, "total") {
                        self.offset = 0;
                        self.next_read = None;
                    } else {
                        self.data = page;
                    }
                }
                Err(e) => self.error = e,
            }
        }
        if self.next_read.is_none_or(|next| next <= Instant::now())
            && !api.busy(LIST)
            && api.send(LIST, self.filter.page(self.offset, PAGE))
        {
            self.requested = Some((self.filter.clone(), self.offset));
            self.next_read = Some(Instant::now() + Duration::from_secs(12));
            self.collect.refresh_drafts(api);
        }
        if let Some(next) = self.next_read {
            ui.ctx().request_repaint_after(
                next.saturating_duration_since(Instant::now())
                    .max(Duration::from_millis(100)),
            );
        }
    }

    // The offset used for an adjacent page belongs only to the viewer.
    fn adjacent(&mut self, api: &mut Api, current: usize, back: bool) {
        if back && current == 0 {
            api.notify("已到第一项。");
            return;
        }
        let start = if back {
            current.saturating_sub(PAGE)
        } else {
            current + 1
        };
        let limit = if back { current - start } else { PAGE };
        self.request(
            api,
            Request::Adjacent { start, back },
            self.filter.page(start, limit),
        );
    }

    fn receive(&mut self, api: &mut Api) {
        let Some(result) = api.take(POST) else { return };
        let Some(request) = self.pending.take() else {
            return;
        };
        let v = match result {
            Ok(v) => v,
            Err(e) => {
                api.notify(e);
                self.next_read = None;
                if matches!(request, Request::Sync)
                    && let Some(d) = &self.detail
                {
                    self.request(api, Request::Detail, read_post(&d.post["id"]));
                }
                return;
            }
        };
        match request {
            Request::Adjacent { start, back } => {
                let posts = arr(&v["items"]);
                let mut found = posts
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p["cover"].is_object());
                if let Some((i, p)) = if back {
                    found.next_back()
                } else {
                    found.next()
                } {
                    self.request(api, Request::Jump(start + i, back), read_post(&p["id"]));
                } else if back && start > 0 {
                    self.adjacent(api, start, true);
                } else if !back && !posts.is_empty() && start + posts.len() < n(&v, "total") {
                    self.adjacent(api, start + posts.len() - 1, false);
                } else {
                    api.notify("这个方向没有更多媒体了。");
                }
            }
            Request::Clear => {
                api.notify(format!("已移除 {} 条主帖记录。", n(&v, "removed")));
                self.next_read = None;
            }
            Request::Forget => {
                self.detail = None;
                self.next_read = None;
                api.notify("已从资源库移出，原帖和本地文件保持不变。");
            }
            Request::Seen => {
                self.next_read = None;
                if let Some(d) = &self.detail {
                    self.request(api, Request::Detail, read_post(&d.post["id"]));
                }
            }
            Request::Sync => {
                self.next_read = None;
                if let Some(d) = &mut self.detail {
                    d.post = v;
                    if d.files(&self.filter).is_empty() {
                        d.zone = 0;
                        d.kind = 0;
                    }
                }
            }
            Request::Cover(_, _) | Request::Jump(_, _) | Request::Detail => {
                let mut d = Detail {
                    post: v,
                    kind: self.filter.kind,
                    ..Default::default()
                };
                if d.post["sourceStatus"] != "deleted" {
                    match request {
                        Request::Cover(i, id) => {
                            d.feed = Some(i);
                            d.viewer = d.files(&self.filter).iter().position(|f| f["id"] == id);
                        }
                        Request::Jump(i, back) => {
                            d.feed = Some(i);
                            let count = d.files(&self.filter).len();
                            if count != 0 {
                                d.viewer = Some(if back { count - 1 } else { 0 });
                            }
                        }
                        _ => (),
                    }
                }
                if d.viewer.is_none() {
                    d.feed = None;
                }
                if d.files(&self.filter).is_empty() {
                    d.kind = 0;
                }
                self.detail = Some(d);
            }
        }
    }

    pub(super) fn ui(&mut self, ui: &mut Ui, api: &mut Api) {
        self.pictures.begin(ui.ctx(), api);
        self.receive(api);
        if self.collect.poll(api) {
            self.next_read = None;
        }
        if self.collect.open {
            self.collect.ui(ui, api, &mut self.pictures);
        } else if self.detail.is_some() {
            self.show_detail(ui, api);
        } else {
            self.list(ui, api);
            self.browse(ui, api);
        }
        if let Some((prompt, _)) = &self.confirm {
            let mut yes = false;
            let dialog = egui::Modal::new(egui::Id::new("library.confirm")).show(ui.ctx(), |ui| {
                ui.set_width(360.);
                ui.heading("确认移除");
                ui.label(prompt);
                ui.horizontal(|ui| {
                    if ui.button("取消").clicked() {
                        ui.close();
                    }
                    if ui
                        .button(RichText::new("确认移除").color(ui.visuals().error_fg_color))
                        .clicked()
                    {
                        yes = true;
                    }
                });
            });
            if yes {
                if let Some((_, input)) = self.confirm.take() {
                    self.request(
                        api,
                        if input["action"] == "forget" {
                            Request::Forget
                        } else {
                            Request::Clear
                        },
                        input,
                    );
                }
            } else if dialog.should_close() {
                self.confirm = None;
            }
        }
        self.pictures.end();
    }

    fn browse(&mut self, ui: &mut Ui, api: &mut Api) {
        let before = self.filter.clone();
        let total = n(&self.data, "total");
        ui.horizontal_wrapped(|ui| {
            ui.heading("资源库");
            if total > 0 {
                ui.weak(format!("{total} 帖"));
            }
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.filter.query)
                    .desired_width((ui.available_width() - 366.).clamp(200., 520.))
                    .hint_text("搜索主帖、文件名、标签或频道   /"),
            );
            if !ui.ctx().wants_keyboard_input() && ui.input(|i| i.key_pressed(Key::Slash)) {
                edit.request_focus();
            }
            if ui.button("刷新").clicked() {
                self.pictures = Pictures::default();
                self.next_read = None;
            }
            ui.add_enabled_ui(!api.busy(POST), |ui| self.collect.buttons(ui, api));
        });
        ui.add_space(10.);
        if total != 0 || self.filter != Filter::default() {
            self.filter
                .tools(ui, arr(&self.data["channels"]), &mut self.view);
        }
        let deleted = n(&self.data, "deletedCount");
        if deleted > 0
            && ui
                .link(format!("一键移除已删除主帖（{deleted}）"))
                .clicked()
        {
            self.confirm = Some((
                format!(
                    "将移除本账号全部频道中已确认删除的 {deleted} 条主帖记录，包括筛选范围外的帖子。所有本地文件都会保留。"
                ),
                json!({"action":"forgetDeleted","deletedToken":self.data["deletedToken"]}),
            ));
        }
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        }
        if pager(ui, &mut self.offset, total) {
            self.next_read = None;
        }
        ui.add_space(8.);
        if self.data.is_null() && api.busy(LIST) {
            ui.spinner();
        } else if total == 0 && self.error.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.25).max(8.));
                ui.heading(if self.filter == Filter::default() {
                    "暂无收录的主帖"
                } else {
                    "没有符合条件的帖子"
                });
                ui.add_space(8.);
                ui.weak(if self.filter.unseen {
                    "在帖子详情中检查更新后，新发现的媒体会出现在这里。"
                } else if self.filter != Filter::default() {
                    "试试其他关键词，或清除筛选。"
                } else {
                    "选择你管理的频道，或粘贴一条主帖链接来预览。"
                });
            });
        } else {
            let mut open = None;
            let mut tag = None;
            let posts = arr(&self.data["items"]);
            let busy = api.busy(POST);
            ScrollArea::vertical()
                .id_salt(("library.cards", self.offset))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let columns = columns(ui, self.view);
                    for (row, group) in posts.chunks(columns).enumerate() {
                        ui.columns(columns, |cells| {
                            for (i, (cell, post)) in cells.iter_mut().zip(group).enumerate() {
                                let index = row * columns + i;
                                cell.push_id(post["id"].as_str(), |ui| {
                                    let (preview, details, chosen) =
                                        post_card(ui, api, &mut self.pictures, post, self.view);
                                    if let Some(t) = chosen {
                                        tag = Some(t);
                                    }
                                    if !busy && (preview || details) {
                                        let req = if preview && post["cover"].is_object() {
                                            Request::Cover(
                                                self.offset + index,
                                                text(&post["cover"], "id").to_owned(),
                                            )
                                        } else {
                                            Request::Detail
                                        };
                                        open = Some((req, read_post(&post["id"])));
                                    }
                                });
                            }
                        });
                        ui.add_space(10.);
                    }
                });
            if let Some(tag) = tag {
                self.filter.toggle(&tag);
            }
            if let Some((op, p)) = open {
                self.request(api, op, p);
            }
        }
        if self.filter != before {
            self.offset = 0;
            self.next_read = Some(Instant::now() + Duration::from_millis(180));
            ui.ctx().request_repaint_after(Duration::from_millis(190));
        }
    }
}

fn columns(ui: &Ui, view: usize) -> usize {
    if view == 2 {
        1
    } else {
        (ui.available_width() / if view == 1 { 375. } else { 241. })
            .floor()
            .clamp(1., 6.) as usize
    }
}

fn post_card(
    ui: &mut Ui,
    api: &mut Api,
    pic: &mut Pictures,
    post: &V,
    view: usize,
) -> (bool, bool, Option<String>) {
    let mut preview = false;
    let mut details = false;
    let mut tag = None;
    let list = view == 2;
    let lay = if list {
        egui::Layout::left_to_right(egui::Align::Center)
    } else {
        egui::Layout::top_down(egui::Align::Min)
    };
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), if list { 86. } else { 0. }),
        lay,
        |ui| {
            let width = if list { 138. } else { ui.available_width() };
            let file = &post["cover"];
            let r = pic.draw(ui, api, file, vec2(width, width * 0.62), false);
            if ui.is_rect_visible(r.rect) {
                let count = n(post, "files");
                if count > 0 {
                    let label = if count == 1 {
                        kind_label(file).to_string()
                    } else {
                        format!("{count} 项")
                    };
                    badge(ui, r.rect, &label, false);
                }
                let state = match text(post, "sourceStatus") {
                    "deleted" => "原帖已删除".into(),
                    "unavailable" => "暂时不可访问".into(),
                    _ if n(post, "unseen") > 0 => format!("新增 {} 项", n(post, "unseen")),
                    _ => String::new(),
                };
                if !state.is_empty() {
                    badge(ui, r.rect, &state, true);
                }
            }
            preview = r.clicked();
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 3.;
                ui.horizontal(|ui| {
                    let width = (ui.available_width() - 80.).max(36.);
                    let title = text(post, "title");
                    let title = if title.is_empty() {
                        "查看详情"
                    } else {
                        title
                    };
                    details = ui
                        .add_sized(
                            [width, 24.],
                            Label::new(RichText::new(title).size(16.).strong())
                                .truncate()
                                .sense(egui::Sense::click()),
                        )
                        .on_hover_text(format!("{title} · 查看详情"))
                        .clicked();
                    telegram(ui, api, post, None, "Telegram");
                });
                ui.add(
                    Label::new(
                        RichText::new(format!("{}  ·  {}", text(post, "channelTitle"), when(post)))
                            .weak()
                            .size(13.),
                    )
                    .truncate(),
                );
                if !arr(&post["tags"]).is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        for t in arr(&post["tags"]).iter().filter_map(V::as_str).take(3) {
                            let label: String = t.chars().take(14).collect();
                            if ui
                                .link(RichText::new(label).size(13.))
                                .on_hover_text(t)
                                .clicked()
                            {
                                tag = Some(t.to_owned());
                            }
                        }
                    });
                }
            });
        },
    );
    (preview, details, tag)
}

impl Detail {
    fn files(&self, filter: &Filter) -> Vec<&V> {
        let area = ["", "main", "comment"][self.zone];
        let words = if self.feed.is_some() {
            let body = format!(
                "{} {} {}",
                text(&self.post, "title"),
                text(&self.post, "text"),
                text(&self.post, "channelTitle")
            )
            .to_lowercase();
            filter
                .query
                .split_whitespace()
                .map(str::to_lowercase)
                .filter(|w| !body.contains(w))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        arr(&self.post["media"])
            .iter()
            .filter(|f| {
                f["zone"] != "bot"
                    && (self.zone == 0 || f["zone"] == area)
                    && (self.kind == 0 || f["kind"] == KINDS[self.kind].0)
                    && (self.feed.is_none() || f["sourceDeleted"] != true)
                    && words
                        .iter()
                        .all(|w| text(f, "name").to_lowercase().contains(w))
            })
            .collect()
    }
}

impl Library {
    fn show_detail(&mut self, ui: &mut Ui, api: &mut Api) {
        let Some(mut detail) = self.detail.take() else {
            return;
        };
        let busy = api.busy(POST);
        let esc = self.confirm.is_none() && ui.input(|i| i.key_pressed(Key::Escape));
        if let Some(index) = detail.viewer {
            let files = detail.files(&self.filter);
            if let Some(file) = files.get(index) {
                let mut zoom = detail.zoom;
                let nav = viewer(
                    ui,
                    api,
                    &mut self.pictures,
                    &detail.post,
                    file,
                    index,
                    files.len(),
                    detail.feed.is_some(),
                    &mut zoom,
                );
                let count = files.len();
                detail.zoom = zoom;
                if esc || nav == Nav::Back {
                    self.pending = None;
                    if detail.feed.is_some() {
                        return;
                    }
                    detail.viewer = None;
                } else if nav == Nav::Details {
                    self.pending = None;
                    detail.feed = None;
                    detail.viewer = None;
                } else if !busy && matches!(nav, Nav::Next | Nav::Previous) {
                    let back = nav == Nav::Previous;
                    if let Some(i) = index
                        .checked_add_signed(if back { -1 } else { 1 })
                        .filter(|i| *i < count)
                    {
                        detail.viewer = Some(i);
                        detail.zoom = false;
                    } else if let Some(i) = detail.feed {
                        self.adjacent(api, i, back);
                    }
                }
            } else {
                detail.viewer = None;
            }
            self.detail = Some(detail);
            return;
        }
        let post = &detail.post;
        let deleted = post["sourceStatus"] == "deleted";
        let mut back = esc;
        ui.horizontal(|ui| {
            back |= ui.button("返回资源库").clicked();
            ui.add(Label::new(RichText::new(text(post, "title")).heading()).truncate());
        });
        if back {
            self.pending = None;
            self.next_read = None;
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.weak(format!(
                "{}  ·  {}  ·  {} 项媒体",
                text(post, "channelTitle"),
                when(post),
                n(post, "files")
            ));
            telegram(ui, api, post, None, "在 Telegram 查看原帖");
        });
        ui.add_enabled_ui(!busy,|ui|ui.horizontal_wrapped(|ui|{
            if !deleted {
                let label=if post["sourceStatus"]=="unavailable" {"重新检查"}
                    else if post["done"]==true {"检查更新"} else if post["cursor"].is_string() {"继续读取评论"} else {"读取评论"};
                let update=primary(ui,label).clicked();
                let reset=post["cursor"].is_string() && ui.button("从头核对").clicked();
                if update||reset {
                    self.request(api,Request::Sync,json!({"action":"syncPost","id":post["id"],"reset":reset,"browseOnly":true}));
                }
            }
            if n(post,"unseen")>0 && ui.button(format!("标为已查看（{} 项）",n(post,"unseen"))).clicked(){
                self.request(api,Request::Seen,json!({"action":"seen","id":post["id"]}));
            }
            if ui.button("移出资源库").clicked(){
                self.confirm=Some(("只移除本帖的收录记录，Telegram 原帖和本地文件都会保留。".to_owned(),json!({"action":"forget","id":post["id"]})));
            }
        }));
        if busy {
            ui.spinner();
        }
        if deleted {
            ui.weak("原帖已删除，以下为已收录的记录。");
        }
        if post["sourceStatus"] == "unavailable" {
            ui.weak("暂时不可访问，已保留本地记录。");
        }
        if let Some(w) = post["warning"].as_str().filter(|s| !s.is_empty()) {
            ui.label(w);
        }
        if !text(post, "text").is_empty() && post["text"] != post["title"] {
            ui.collapsing("主帖正文", |ui| {
                ScrollArea::vertical()
                    .id_salt("caption")
                    .max_height(105.)
                    .show(ui, |ui| ui.label(text(post, "text")));
            });
        }
        let old = (detail.zone, detail.kind);
        ui.horizontal_wrapped(|ui| {
            for (i, z) in ["全部位置", "主帖附件", "评论区媒体"].iter().enumerate() {
                ui.selectable_value(&mut detail.zone, i, *z);
            }
            ui.separator();
            choose_kind(ui, &mut detail.kind);
        });
        if (detail.zone, detail.kind) != old {
            detail.offset = 0;
        }
        let files = detail.files(&self.filter);
        let mut offset = if detail.offset < files.len() {
            detail.offset
        } else {
            0
        };
        pager(ui, &mut offset, files.len());
        if files.is_empty() {
            ui.weak("暂无符合条件的媒体。");
        }
        let mut open = None;
        ScrollArea::vertical()
            .id_salt(("detail", text(post, "id"), offset, detail.zone, detail.kind))
            .show(ui, |ui| {
                let cols = columns(ui, 0);
                for (r, row) in files[offset..files.len().min(offset + PAGE)]
                    .chunks(cols)
                    .enumerate()
                {
                    ui.columns(cols, |cells| {
                        for (c, (ui, f)) in cells.iter_mut().zip(row).enumerate() {
                            let missing = deleted || f["sourceDeleted"] == true;
                            if !missing {
                                let w = ui.available_width();
                                let resp = self.pictures.draw(ui, api, f, vec2(w, w * 0.62), false);
                                if resp.clicked() && !busy {
                                    open = Some(offset + r * cols + c);
                                }
                                if f["unseen"] == true {
                                    badge(ui, resp.rect, "新增", true);
                                }
                                badge(ui, resp.rect, kind_label(f), false);
                            }
                            ui.add(Label::new(RichText::new(text(f, "name")).strong()).truncate())
                                .on_hover_text(text(f, "name"));
                            ui.horizontal_wrapped(|ui| {
                                ui.weak(format!(
                                    "{}  ·  {}",
                                    if f["zone"] == "comment" {
                                        "评论区"
                                    } else {
                                        "主帖"
                                    },
                                    bytes(n(f, "size") as u64)
                                ));
                                if missing {
                                    ui.weak("已删除");
                                } else {
                                    telegram(ui, api, post, Some(f), "Telegram");
                                }
                            });
                        }
                    });
                    ui.add_space(12.);
                }
            });
        detail.offset = offset;
        detail.viewer = open;
        detail.zoom = false;
        self.detail = Some(detail);
    }
}

#[derive(PartialEq)]
enum Nav {
    Stay,
    Back,
    Details,
    Next,
    Previous,
}

#[allow(clippy::too_many_arguments)]
fn viewer(
    ui: &mut Ui,
    api: &mut Api,
    pictures: &mut Pictures,
    post: &V,
    file: &V,
    index: usize,
    count: usize,
    feed: bool,
    zoom: &mut bool,
) -> Nav {
    let mut nav = Nav::Stay;
    ui.horizontal(|ui| {
        if ui.button("返回  Esc").clicked() {
            nav = Nav::Back;
        }
        if feed && ui.button("查看详情").clicked() {
            nav = Nav::Details;
        }
        if ui
            .button(if *zoom {
                "适应窗口"
            } else {
                "放大预览"
            })
            .clicked()
        {
            *zoom = !*zoom;
        }
        telegram(ui, api, post, Some(file), "在 Telegram 查看");
        ui.add(Label::new(RichText::new(text(post, "title")).strong()).truncate());
    });
    ui.add_space(5.);
    let size = vec2(ui.available_width(), (ui.available_height() - 65.).max(90.));
    if *zoom {
        ScrollArea::both()
            .id_salt(("lib.zoom", text(file, "id")))
            .max_width(size.x)
            .max_height(size.y)
            .show(ui, |ui| {
                if pictures.draw(ui, api, file, size * 1.75, true).clicked() {
                    *zoom = false;
                }
            });
    } else if pictures.draw(ui, api, file, size, true).clicked() {
        *zoom = true;
    }
    ui.horizontal(|ui| {
        if ui
            .add_enabled(feed || index > 0, Button::new("上一项"))
            .clicked()
            || ui.input(|i| i.key_pressed(Key::ArrowLeft))
        {
            nav = Nav::Previous;
        }
        ui.label(format!("{} / {count}", index + 1));
        if ui
            .add_enabled(feed || index + 1 < count, Button::new("下一项"))
            .clicked()
            || ui.input(|i| i.key_pressed(Key::ArrowRight))
        {
            nav = Nav::Next;
        }
        ui.weak(if file["zone"] == "comment" {
            "评论区"
        } else {
            "主帖"
        });
        ui.weak(bytes(n(file, "size") as u64));
        ui.add(Label::new(text(file, "name")).truncate());
    });
    nav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browse_and_preview_share_search_terms_but_detail_shows_all_files() {
        let mut f = Filter {
            query: "摄影 LAKE".into(),
            kind: 2,
            ..Default::default()
        };
        f.toggle("#风景");
        let q = f.page(24, 24);
        assert_eq!(q["browseOnly"], true);
        assert_eq!(q["kind"], "video");
        assert_eq!(q["offset"], 24);
        assert_eq!(q["tags"], json!(["#风景"]));
        let mut d = Detail {
            post: json!({"channelTitle":"旅行摄影","media":[
                {"kind":"photo","zone":"main","name":"lake.jpg"},
                {"kind":"video","zone":"main","name":"sea.mp4"},
                {"kind":"video","zone":"comment","name":"Lake.mp4"},
                {"kind":"video","zone":"comment","name":"lake.mov","sourceDeleted":true}
            ]}),
            kind: f.kind,
            feed: Some(0),
            ..Default::default()
        };
        let items = d.files(&f);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["name"], "Lake.mp4");
        d.feed = None;
        d.kind = 0;
        assert_eq!(d.files(&f).len(), 4);
        d.zone = 2;
        assert_eq!(d.files(&f).len(), 2);
    }
}
