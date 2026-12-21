//! Subscriptions use the same Rule and matching semantics as the background monitor.
mod editor;
mod list;
mod preview;

use super::{
    Api, bytes, date,
    tasks::{color, pages, progress, state_name},
};
use crate::{
    app::{matches as search_matches, text},
    rules::Rule,
};
use editor::Editor;
use egui::{self, Button, Frame, RichText, ScrollArea, TextEdit, Ui};
use preview::Preview;
use serde_json::{Value as V, json};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_secs(7);
const PAGE: usize = 12;

fn rows(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn n(v: &V) -> u64 {
    v.as_u64().unwrap_or_default()
}
fn when(v: &V) -> String {
    date(v.as_i64().unwrap_or_default())
}
fn label(state: &str) -> &'static str {
    match state {
        "watching" => "监听中",
        "scanning" => "检查中",
        "scheduled" => "等待时段",
        "downloading" => "下载中",
        "archived" => "已归档",
        "paused" => "已暂停",
        "attention" => "待我处理",
        _ => "待检查",
    }
}
fn kind(s: &str) -> &'static str {
    match s {
        "video" => "视频",
        "photo" => "图片",
        "audio" => "音频",
        "document" => "文档",
        "other" => "其他",
        _ => "附件",
    }
}
fn media(r: &Rule) -> String {
    let mut parts = Vec::new();
    for (zone, list) in [("主帖", &r.main), ("评论", &r.comments)] {
        if !list.is_empty() {
            let names = if list.len() == 5 {
                "全部媒体".into()
            } else {
                list.iter().map(|k| kind(k)).collect::<Vec<_>>().join("、")
            };
            parts.push(format!("{zone}{names}"));
        }
    }
    if parts.is_empty() {
        "尚未选择媒体".into()
    } else {
        parts.join(" + ")
    }
}
fn range(r: &Rule) -> &'static str {
    match (r.kind.as_str(), r.range.as_str()) {
        ("post", "new") => "仅跟踪新增评论",
        ("post", _) => "含现有内容及新增评论",
        (_, "all") => "全部历史及新帖",
        (_, "month") => "最近 30 天及新帖",
        _ => "仅跟踪新帖",
    }
}
fn details(ui: &mut Ui, r: &Rule) {
    let hours = if r.start.is_empty() && r.end.is_empty() {
        "全天".to_owned()
    } else {
        format!(
            "{} 至 {}{}（北京时间）",
            r.start,
            if r.end < r.start { "次日 " } else { "" },
            r.end
        )
    };
    egui::Grid::new("rule-summary")
        .num_columns(2)
        .spacing([16., 6.])
        .max_col_width((ui.available_width() - 100.).max(140.))
        .show(ui, |ui| {
            for (k, v) in [
                ("起始范围", range(r)),
                ("下载内容", &media(r)),
                ("主帖包含", &r.filter),
                ("执行时段", &hours),
                ("保存目录", &r.dir),
                (
                    "重复文件",
                    if r.dup == "keep" {
                        "重复文件另存"
                    } else {
                        "跳过已下载的文件"
                    },
                ),
            ] {
                if v.is_empty() {
                    continue;
                }
                ui.weak(k);
                ui.label(v);
                ui.end_row();
            }
        });
}
fn check_report(item: &V) -> String {
    let desc = match text(item, "scope") {
        "post" => format!("复查主帖，读取 {} 条评论", n(&item["comments"])),
        "error" => return format!("未完成检查。{}", text(item, "issue")),
        "head" => format!("频道首页，检查 {} 帖", n(&item["posts"])),
        _ => format!("频道续页，检查 {} 帖", n(&item["posts"])),
    };
    let extra = if !text(item, "issue").is_empty() {
        text(item, "issue")
    } else if item["more"] == true {
        "其余分页将继续检查。"
    } else {
        ""
    };
    format!("{desc}，发现 {} 项新文件。{extra}", n(&item["newFiles"]))
}

struct Prompt {
    title: String,
    body: String,
    accept: &'static str,
    request: V,
}

#[derive(Default)]
pub(super) struct Rules {
    query: String,
    tab: usize,
    offset: usize,
    selected: String,
    targeting: bool,
    items: V,
    fetching: Option<bool>,
    due: Option<Instant>,
    editor: Option<Editor>,
    editing: bool,
    reviews: Option<V>,
    preview: Option<Preview>,
    prompt: Option<Prompt>,
    // Draft remains immutable while checking destination, overlaps and committing.
    next: Option<V>,
    dir_info: String,
    error: String,
}

impl Rules {
    pub(super) fn select(&mut self, id: &str) {
        self.tab = 0;
        self.query.clear();
        self.offset = 0;
        self.selected = id.into();
        self.targeting = !id.is_empty();
        self.reviews = None;
        self.preview = None;
        self.editing = false;
        self.prompt = None;
        self.reload();
    }
    fn reload(&mut self) {
        self.items = V::Null;
        self.fetching = None;
        self.due = None;
        self.error.clear();
    }
    fn begin_edit(&mut self, api: &Api, r: Option<Rule>) {
        if self.editor.is_some() {
            self.error = "请先继续填写或放弃未提交的订阅草稿。".into();
            return;
        }
        self.editor = Some(Editor::new(api, r));
        self.editing = true;
        self.dir_info.clear();
        self.error.clear();
    }
    fn run(&mut self, api: &mut Api, req: V) {
        if api.send("rules.action", req) {
            self.error.clear();
        }
    }
    fn change(&mut self, api: &mut Api, r: &Rule, op: &str) {
        let req = json!({"action":"ruleAction","id":r.id,"op":op,"revision":r.revision});
        let (name, note) = match op {
            "check" => {
                self.run(api, req);
                return;
            }
            "restore" => {
                if api.send("rules.conflicts", json!({"action":"rules","candidate":r})) {
                    self.next = Some(req);
                }
                return;
            }
            "archive" => (
                "归档订阅",
                "保留下载文件和批次。可从已归档列表恢复到暂停状态。".to_owned(),
            ),
            "pause" => (
                "暂停订阅",
                "暂停检查新内容和启动后续文件。已开始的文件会收尾，手动任务不受影响。".to_owned(),
            ),
            "enable" => (
                "启用订阅",
                format!(
                    "{} · {}。保存到 {}。{}手动暂停的批次不会自动启动。",
                    range(r),
                    media(r),
                    r.dir,
                    if r.range == "all" {
                        "补查历史可能消耗较多流量和磁盘。"
                    } else {
                        ""
                    }
                ),
            ),
            _ => return,
        };
        self.prompt = Some(Prompt {
            title: format!("{name}「{}」", r.name),
            body: note,
            accept: name,
            request: req,
        });
    }
    fn conflicts(&mut self, req: V, result: &V) {
        let restore = req["op"] == "restore";
        let exact = &result["exact"];
        if exact.is_object() {
            self.prompt = Some(Prompt {
                title: "已有相同订阅".into(),
                body: format!(
                    "「{}」已使用相同来源、条件和保存策略。{}",
                    text(exact, "name"),
                    if restore {
                        "原订阅仍留在归档中。"
                    } else {
                        "打开已有订阅将放弃当前草稿。"
                    }
                ),
                accept: "查看已有订阅",
                request: json!({"action":"viewExisting","id":exact["id"],"restore":restore}),
            });
            return;
        }
        let overlaps = rows(&result["overlaps"]);
        let mut note = if restore {
            "恢复后订阅保持暂停，需要手动启用。".to_owned()
        } else {
            self.dir_info.clone()
        };
        if !overlaps.is_empty() {
            let names = overlaps
                .iter()
                .take(3)
                .map(|r| text(r, "name"))
                .collect::<Vec<_>>()
                .join("、");
            note.push_str(&format!(
                "\n与「{}」等 {} 条订阅可能重复。已排队的文件不会重复入队。",
                names,
                overlaps.len()
            ));
            if req["rule"]["dup"] == "keep"
                || overlaps.iter().any(|r| r["dup"] == "keep")
                || (restore
                    && rows(&self.items["items"])
                        .iter()
                        .any(|r| r["id"] == req["id"] && r["dup"] == "keep"))
            {
                note.push_str("有订阅选择了重复另存，可能保存多份。");
            }
        }
        if !restore
            && req["rule"]["enabled"] == true
            && req["rule"]["range"] == "all"
            && (req["rule"]["id"] == "" || req["rescan"] == true)
        {
            note.push_str("\n将补查已有内容，可能占用较多磁盘和流量。");
        }
        self.prompt = Some(Prompt {
            title: if !overlaps.is_empty() {
                "订阅范围可能重叠"
            } else if restore {
                "恢复订阅"
            } else {
                "确认保存订阅"
            }
            .into(),
            body: note,
            accept: if restore {
                "恢复为暂停"
            } else if req["rule"]["id"] != "" {
                "保存更改"
            } else if req["rule"]["enabled"] == true {
                "保存并启用"
            } else {
                "保存为暂停"
            },
            request: req,
        });
    }
    fn confirm(&mut self, ui: &Ui, api: &mut Api) {
        let Some(prompt) = self.prompt.take() else {
            return;
        };
        let mut yes = false;
        let mut no = false;
        let response = egui::Modal::new("confirm_rule".into()).show(ui.ctx(), |ui| {
            ui.set_width(440.);
            ui.heading(prompt.title.as_str());
            if prompt.request["action"] == "saveRule"
                && let Ok(rule) = serde_json::from_value::<Rule>(prompt.request["rule"].clone())
            {
                ui.label(&rule.source);
                details(ui, &rule);
                ui.separator();
            }
            ui.label(prompt.body.as_str());
            ui.horizontal(|ui| {
                no = ui.button("取消").clicked();
                yes = ui.button(RichText::new(prompt.accept).strong()).clicked();
            });
        });
        if yes {
            match text(&prompt.request, "action") {
                "viewExisting" => {
                    if prompt.request["restore"] != true {
                        self.editor = None;
                    }
                    self.select(text(&prompt.request, "id"));
                }
                "discard" => {
                    self.editor = None;
                    self.editing = false;
                    self.error.clear();
                }
                _ => self.run(api, prompt.request),
            }
        } else if !no && !response.should_close() {
            self.prompt = Some(prompt)
        }
    }

    pub(super) fn poll(&mut self, api: &mut Api) {
        if let Some(res) = api.take("rules.ack")
            && let Err(e) = res
        {
            api.notify(format!("订阅已保存，请核对回执。{e}"))
        }
        if let Some(res) = api.take("rules.action") {
            match res {
                Ok(r) => {
                    if let Some(op) = r["deliveryId"].as_str() {
                        api.send(
                            "rules.ack",
                            json!({"action":"acknowledge","operationId":op}),
                        );
                        self.editor = None;
                    }
                    let archived = r["archived"] == true;
                    self.select(text(&r, "id"));
                    if archived {
                        self.tab = 3;
                    }
                    api.notify(if archived {
                        "已归档，原文件和批次保留"
                    } else if r["checkPending"] == true {
                        "已请求检查，结果会显示在最近动态"
                    } else if r["enabled"] == true {
                        "订阅已更新并启用"
                    } else {
                        "订阅已更新，当前为暂停状态"
                    });
                }
                Err(e) => self.error = e,
            }
        }
        if let Some(res) = api.take("rules.dir") {
            match res {
                Err(e) => {
                    self.next = None;
                    self.error = e;
                }
                Ok(v) => {
                    self.dir_info = format!(
                        "{}可用空间 {}。{}",
                        if v["exists"] == true {
                            ""
                        } else {
                            "首次保存时创建目录。"
                        },
                        bytes(n(&v["freeBytes"])),
                        if v["nonEmpty"] == true {
                            "目录中已有文件，无记录的文件可能再次下载，同名时另存。"
                        } else {
                            ""
                        }
                    );
                    if let Some(req) = &self.next {
                        api.send(
                            "rules.conflicts",
                            json!({"action":"rules","candidate":req["rule"]}),
                        );
                    }
                }
            }
        }
        if let Some(res) = api.take("rules.conflicts")
            && let Some(req) = self.next.take()
        {
            match res {
                Ok(v) => self.conflicts(req, &v),
                Err(e) => self.error = e,
            }
        }
        if let Some(res) = api.take("rules.channels")
            && let Some(editor) = &mut self.editor
        {
            match res {
                Ok(v) => editor.channels = v,
                Err(e) => self.error = e,
            }
        }
        if let Some(res) = api.take("rules.reviews") {
            match res {
                Ok(v) => self.reviews = Some(v),
                Err(e) => self.error = e,
            }
        }
        if let Some(res) = api.take("rules.preview")
            && let Some(preview) = &mut self.preview
        {
            preview.receive(api, res);
        }
        if let Some(res) = api.take("rules.list")
            && self.fetching.take() == Some(self.tab == 3)
        {
            match res {
                Err(e) => self.error = e,
                Ok(v) => {
                    if self.targeting {
                        if let Some(i) = rows(&v["items"])
                            .iter()
                            .position(|r| r["id"] == self.selected)
                        {
                            self.offset = i / PAGE * PAGE;
                        } else if self.tab != 3 {
                            self.tab = 3;
                            self.reload();
                            return;
                        } else {
                            self.error = "当前账号找不到这条订阅。".into();
                        }
                        self.targeting = false;
                    }
                    self.items = v;
                }
            }
        }
    }
    fn busy(api: &Api) -> bool {
        [
            "rules.action",
            "rules.conflicts",
            "rules.dir",
            "rules.reviews",
            "rules.channels",
            "rules.ack",
        ]
        .iter()
        .any(|k| api.busy(k))
    }
    pub(super) fn ui(&mut self, ui: &mut Ui, api: &mut Api) {
        self.poll(api);
        if let Some(preview) = &mut self.preview {
            if preview.ui(ui, api) {
                self.preview = None;
            }
            return;
        }
        let busy = Self::busy(api);
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal_wrapped(|ui| {
                if self.editing {
                    if ui.button("返回订阅").clicked() {
                        self.editing = false;
                        self.error.clear();
                    }
                    ui.heading(
                        if self.editor.as_ref().is_some_and(|e| !e.form.id.is_empty()) {
                            "编辑订阅"
                        } else {
                            "新建订阅"
                        },
                    );
                } else {
                    ui.heading("自动订阅");
                    if self.editor.is_some() {
                        if ui.button("继续填写草稿").clicked() {
                            self.editing = true;
                            self.error.clear();
                        }
                    } else if ui.button(RichText::new("＋ 新建订阅").strong()).clicked() {
                        self.begin_edit(api, None);
                    }
                    if ui.button("刷新").clicked() {
                        self.error.clear();
                        self.due = None;
                    }
                }
            });
        });
        if busy {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("正在处理…");
            });
        }
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        }
        ui.add_space(8.);
        ui.add_enabled_ui(!busy, |ui| {
            if self.editing {
                ScrollArea::vertical()
                    .id_salt("rule-editor")
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.edit(ui, api));
            } else if let Some(reviews) = &self.reviews {
                let mut close = false;
                ScrollArea::vertical()
                    .id_salt("rule-reviews")
                    .show(ui, |ui| {
                        close = ui.button("返回订阅详情").clicked();
                        ui.heading("主帖复查");
                        if rows(&reviews["items"]).is_empty() {
                            ui.weak("没有待核对的主帖。");
                        }
                        for row in rows(&reviews["items"]) {
                            ui.separator();
                            ui.strong(text(row, "title"));
                            ui.label(text(row, "reason"));
                            ui.weak(if row["manual"] == true {
                                "需核对来源权限".into()
                            } else {
                                format!("最早 {} 自动复查", when(&row["nextAt"]))
                            });
                        }
                    });
                if close {
                    self.reviews = None;
                }
            } else {
                self.list(ui, api);
            }
        });
        self.confirm(ui, api);
    }
}
