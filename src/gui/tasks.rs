//! Native download overview. The server owns grouping and batch actions only take real IDs.
mod detail;
use super::{Api, bytes, date};
use crate::app::{matches as search_matches, text};
use egui::{self, Button, Color32, Frame, Layout, RichText, ScrollArea, TextEdit, Ui};
use serde_json::{Value as V, json};
use std::time::{Duration, Instant};

const FILTERS: [(&str, &str); 6] = [
    ("all", "全部"),
    ("active", "进行中"),
    ("waiting", "等待中"),
    ("attention", "待我处理"),
    ("paused", "已暂停"),
    ("completed", "已完成"),
];
const PAGE: usize = 25;
const BATCHES: usize = 10;
const POLL: Duration = Duration::from_secs(3);

fn rows(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn n(v: &V) -> u64 {
    v.as_u64().unwrap_or_default()
}
fn when(v: &V) -> String {
    date(v.as_i64().unwrap_or_default())
}

pub(super) fn pages(ui: &mut Ui, start: usize, total: usize, size: usize) -> Option<usize> {
    if total <= size {
        return None;
    }
    let mut next = None;
    ui.add_space(8.);
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(start > 0, Button::new("上一页")).clicked() {
            next = Some(start.saturating_sub(size));
        }
        ui.label(format!(
            "第 {} / {} 页   共 {} 项",
            start / size + 1,
            total.div_ceil(size),
            total
        ));
        if ui
            .add_enabled(start + size < total, Button::new("下一页"))
            .clicked()
        {
            next = Some(start + size);
        }
    });
    next
}
pub(super) fn state_name(s: &str) -> &'static str {
    match s {
        "queued" => "排队中",
        "running" => "下载中",
        "verifying" => "校验中",
        "retry" => "等待重试",
        "space" => "等待磁盘空间",
        "paused" => "已暂停",
        "attention" => "待我处理",
        "completed" => "已完成",
        "pausing" => "正在暂停",
        "skipped" => "已跳过",
        _ => "等待确认",
    }
}
pub(super) fn color(ui: &Ui, s: &str) -> Color32 {
    let dark = ui.visuals().dark_mode;
    match s {
        "completed" | "watching" => {
            if dark {
                Color32::from_rgb(89, 218, 168)
            } else {
                Color32::from_rgb(9, 126, 94)
            }
        }
        "attention" | "space" => ui.visuals().warn_fg_color,
        "running" | "scanning" | "verifying" | "downloading" => ui.visuals().hyperlink_color,
        _ => ui.visuals().weak_text_color(),
    }
}
fn operation(t: &V) -> Option<(&'static str, &'static str)> {
    if t["batches"].is_object() {
        return None;
    }
    if t["ruleHeld"] == true {
        return Some(("rule", "查看订阅"));
    }
    match text(t, "state") {
        "paused" | "attention" if t["bot"] == true && t["needsEntry"] == true => {
            if t["hasEntry"] == true {
                Some(("recover", "重新请求"))
            } else {
                Some(("repair", "补充入口"))
            }
        }
        "paused" => Some(("resume", "继续")),
        "attention" => Some(("retry", "重试")),
        "running" | "queued" | "retry" => Some(("pause", "暂停")),
        "space" => Some(("checkSpace", "检查空间")),
        _ => None,
    }
}
pub(super) fn progress(t: &V) -> String {
    let mut line = format!("已保存 {} / {} 项", n(&t["saved"]), n(&t["count"]));
    if n(&t["skipped"]) > 0 {
        line.push_str(&format!("   跳过 {}", n(&t["skipped"])))
    }
    line
}
fn bar(ui: &mut Ui, t: &V) {
    let (done, all, speed) = (n(&t["bytes"]), n(&t["totalBytes"]), n(&t["speed"]));
    let live = all > 0 && t["state"] != "completed";
    let mut s = bytes(done);
    if live {
        s.push_str(&format!(" / {}", bytes(all)));
    }
    if speed > 0 {
        s.push_str(&format!("    {}/s", bytes(speed)))
    }
    ui.label(progress(t));
    if live {
        let fraction = (done as f32 / all as f32).clamp(0., 1.);
        ui.add(
            egui::ProgressBar::new(fraction)
                .desired_width(ui.available_width())
                .desired_height(6.0),
        );
        s.push_str(&format!("   {:.0}%", fraction * 100.));
    }
    ui.weak(s);
}

#[derive(Default)]
pub(super) struct Tasks {
    query: String,
    filter: usize,
    scope: String,
    scope_name: String,
    offset: usize,
    expanded: String,
    batch_offset: usize,
    page: V,
    issues: V,
    scans: V,
    // Only apply replies for the view which issued the request.
    pending: Option<V>,
    due: Option<Instant>,
    detail: detail::Detail,
    action: Option<V>,
    confirm: Option<(String, String, V)>,
    error: String,
}

impl Tasks {
    pub(super) fn for_rule(&mut self, id: &str, name: &str) {
        self.scope = id.into();
        self.scope_name = name.into();
        self.filter = 0;
        self.query.clear();
        self.confirm = None;
        self.detail = Default::default();
        self.reset(0);
    }
    pub(super) fn inspect(&mut self, id: &str) {
        if id.is_empty() || id.starts_with("rule:") {
            return;
        }
        self.detail = detail::Detail::new(id);
        self.reload();
    }
    fn reload(&mut self) {
        self.page = V::Null;
        self.error.clear();
        self.due = None;
        self.pending = None;
    }
    fn reset(&mut self, offset: usize) {
        self.offset = offset;
        self.expanded.clear();
        self.batch_offset = 0;
        self.reload();
    }
    fn request(&self) -> V {
        if !self.detail.id.is_empty() {
            return json!({"action":"task","id":self.detail.id,"offset":self.detail.offset,"limit":PAGE});
        }
        json!({"action":"tasks","groupByRule":self.scope.is_empty(),"ruleId":self.scope,
            "expandRuleId":self.expanded,"batchOffset":self.batch_offset,"batchLimit":BATCHES,
            "q":self.query.trim(),"state":FILTERS[self.filter].0,"limit":PAGE,"offset":self.offset})
    }
    fn poll(&mut self, ui: &Ui, api: &mut Api) {
        if let Some(result) = api.take("tasks.page")
            && self.pending.take().is_some_and(|p| p == self.request())
        {
            match result {
                Ok(page) if page["unchanged"] == true => {}
                Ok(page) => {
                    if self.detail.id.is_empty() {
                        let total = n(&page["total"]) as usize;
                        if self.offset > 0 && self.offset >= total {
                            self.reset(total.saturating_sub(1) / PAGE * PAGE);
                        } else {
                            self.page = page;
                        }
                    } else if text(&page, "id") == self.detail.id {
                        self.page = page;
                    }
                }
                Err(e) => self.error = e,
            }
        }
        for (key, slot) in [
            ("tasks.issues", &mut self.issues),
            ("tasks.scans", &mut self.scans),
        ] {
            if let Some(res) = api.take(key) {
                match res {
                    Ok(v) => *slot = v,
                    Err(e) => self.error = e,
                }
            }
        }
        if let Some(res) = api.take("tasks.action")
            && let Some(request) = self.action.take()
        {
            match res {
                Ok(value) => self.after_action(api, &request, value),
                Err(e) => self.error = e,
            }
        }
        if self.confirm.is_some() || self.action.is_some() || self.detail.editing() {
            return;
        }
        let wait = self
            .due
            .map(|t| t.saturating_duration_since(Instant::now()))
            .unwrap_or_default();
        if !wait.is_zero() {
            ui.ctx().request_repaint_after(wait);
            return;
        }
        if api.busy("tasks.page") {
            return;
        }
        let mut req = self.request();
        self.pending = Some(req.clone());
        if self.page["validator"].is_string() {
            req["ifUnchanged"] = self.page["validator"].clone();
        }
        if api.send("tasks.page", req) {
            self.due = Some(Instant::now() + POLL);
            ui.ctx().request_repaint_after(POLL);
            if self.detail.id.is_empty() {
                api.send("tasks.issues", json!({"action":"rules","issuesOnly":true}));
                if self.scope.is_empty() {
                    api.send(
                        "tasks.scans",
                        json!({"action":"scans","summary":true,"kind":"download"}),
                    );
                }
            }
        }
    }
    fn run(&mut self, api: &mut Api, req: V) {
        // Recheck at confirmation time, since a background restore may have
        // opened this scan while the dialog was visible.
        if req["action"] == "forgetScan" && text(&req, "id") == api.active_scan {
            api.notify("草稿正在使用。请在新建下载中返回来源后再丢弃。");
            return;
        }
        if api.send("tasks.action", req.clone()) {
            self.error.clear();
            self.action = Some(req);
        }
    }
    fn after_action(&mut self, api: &mut Api, req: &V, v: V) {
        let id = text(req, "id");
        match text(req, "action") {
            "pauseScope" => {
                let (tasks, rules, scans) = (n(&v["tasks"]), n(&v["rules"]), n(&v["scans"]));
                if tasks + rules + scans == 0 {
                    api.notify("当前没有可暂停的工作");
                    return;
                }
                self.confirm = Some((
                    "暂停全部下载和订阅".into(),
                    format!(
                        "将暂停 {tasks} 个下载批次、{rules} 条订阅和 {scans} 份下载选帖。已保存的文件和断点会保留。"
                    ),
                    json!({"action":"pauseAll","token":v["token"]}),
                ));
                return;
            }
            "pauseAll" | "restoreAll" => {
                let verb = if req["action"] == "restoreAll" {
                    "已恢复"
                } else {
                    "已暂停"
                };
                let stopping = n(&v["stopping"]);
                api.notify(format!(
                    "{} {} 项，正在收尾 {} 项，未变更 {} 项",
                    verb,
                    n(&v["applied"]).saturating_sub(stopping),
                    stopping,
                    n(&v["unchanged"])
                ));
            }
            "checkDir" => {
                self.check_relocation(v);
                return;
            }
            "forgetScan" => api.notify("已丢弃下载草稿"),
            "taskAction" => match text(req, "op") {
                "source" => {
                    if self.detail.id == id {
                        self.detail.source = v;
                    }
                    return;
                }
                "remove" => {
                    if self.detail.id == id {
                        self.detail = Default::default();
                    }
                    api.notify("已移除任务")
                }
                "repair" => {
                    self.inspect(id);
                    api.notify("入口已核对，继续前需确认重新请求")
                }
                "relocate" => {
                    self.detail.relocate = false;
                    api.notify("已更换目录，任务保持暂停")
                }
                "redownload" => api.notify(if v["existing"] == true {
                    "已有补下载任务"
                } else {
                    "已创建单文件补下载任务"
                }),
                "manual" => api.notify("此批已转为手动，订阅仍将检查新内容"),
                "pause" => api.notify("已请求暂停，正在保留下载进度"),
                _ => api.notify("已提交，请查看最新状态"),
            },
            _ => return,
        }
        self.reload();
    }
    fn action_button(&mut self, ui: &mut Ui, api: &mut Api, t: &V) {
        let Some((op, name)) = operation(t) else {
            return;
        };
        if !ui.button(name).clicked() {
            return;
        }
        let req = json!({"action":"taskAction","id":t["id"],"op":op});
        match op {
            "rule" => api.show_rule(text(t, "ruleId")),
            "repair" => {
                self.inspect(text(t, "id"));
                self.detail.repair = true;
                self.page = t.clone();
            }
            "recover" => {
                self.confirm = Some((
                    "向原机器人重新请求".into(),
                    "将发送已保存的资源入口，核对并继续未完成的文件。".into(),
                    req,
                ))
            }
            _ => self.run(api, req),
        }
    }
    fn batch_row(&mut self, ui: &mut Ui, api: &mut Api, t: &V) {
        let b = &t["batches"];
        let group = b.is_object();
        let rule = text(t, "ruleId");
        let state = text(t, "state");
        let title = if let Some(i) = t["batchNumber"].as_u64() {
            format!("第 {i} 批")
        } else {
            text(t, "title").to_owned()
        };
        let label = if group {
            if n(&b["attention"]) > 0 {
                "待我处理"
            } else if n(&b["active"]) > 0 {
                "进行中"
            } else if n(&b["waiting"]) > 0 {
                "等待中"
            } else {
                state_name(state)
            }
        } else {
            state_name(state)
        };
        let subtitle = if group {
            format!(
                "订阅下载   已完成 {} / {} 批   {}",
                n(&b["completed"]),
                n(&b["total"]),
                text(t, "source")
            )
        } else if t["batchNumber"].is_number() {
            format!("{} 创建", when(&t["created"]))
        } else if t["manual"] == true {
            format!("已转手动 · {}", text(t, "source"))
        } else {
            format!("{}   {}", text(t, "source"), when(&t["updated"]))
        };
        let width = ui.available_width();
        let info = |ui: &mut Ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong(title.as_str());
                ui.colored_label(color(ui, state), label);
            });
            ui.weak(subtitle.as_str());
            if t["ruleHeld"] == true {
                ui.weak("订阅已暂停");
            }
            if !text(t, "issue").is_empty() {
                ui.colored_label(ui.visuals().warn_fg_color, text(t, "issue"));
            }
            if group {
                let counts = [
                    ("attention", "待处理"),
                    ("active", "进行中"),
                    ("waiting", "等待"),
                    ("paused", "暂停"),
                ]
                .into_iter()
                .filter(|&(key, _)| n(&b[key]) > 0)
                .map(|(key, name)| format!("{} 批{name}", n(&b[key])))
                .collect::<Vec<_>>();
                if !counts.is_empty() {
                    ui.weak(counts.join("   "));
                }
            } else if state == "retry" && n(&t["nextAt"]) > 0 {
                ui.weak(format!("预计 {} 重试", when(&t["nextAt"])));
            }
        };
        let wide = width >= 670.;
        if !wide {
            ui.scope(|ui| info(ui));
        }
        ui.horizontal(|ui| {
            if wide {
                ui.allocate_ui_with_layout(
                    egui::vec2((width - 176.) * 0.49, 0.),
                    Layout::top_down(egui::Align::Min),
                    |ui| info(ui),
                );
            }
            let w = (ui.available_width() - 164.).max(135.);
            ui.allocate_ui_with_layout(
                egui::vec2(w, 0.),
                Layout::top_down(egui::Align::Min),
                |ui| bar(ui, t),
            );
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                if group {
                    let open = b["items"].is_array();
                    if ui
                        .button(if open { "收起批次" } else { "展开批次" })
                        .clicked()
                    {
                        self.expanded = if open { String::new() } else { rule.to_owned() };
                        self.batch_offset = 0;
                        self.due = None;
                    }
                } else {
                    if ui.button("详情").clicked() {
                        self.inspect(text(t, "id"))
                    }
                    self.action_button(ui, api, t);
                }
            });
        });
        if let Some(items) = b["items"].as_array() {
            ui.indent(rule, |ui| {
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    ui.strong(format!("{} 个下载批次", n(&b["total"])));
                    if ui.link("查看订阅").clicked() {
                        api.show_rule(rule);
                    }
                });
                for item in items {
                    ui.separator();
                    ui.push_id(text(item, "id"), |ui| self.batch_row(ui, api, item));
                }
                if let Some(start) = pages(
                    ui,
                    n(&b["offset"]) as usize,
                    n(&b["total"]) as usize,
                    BATCHES,
                ) {
                    self.batch_offset = start;
                    self.due = None;
                }
            });
        }
    }

    fn overview(&mut self, ui: &mut Ui, api: &mut Api, page: &V) {
        if self.scope.is_empty() {
            let scans = std::mem::take(&mut self.scans);
            for s in rows(&scans["items"]) {
                let p = &s["progress"];
                ui.horizontal_wrapped(|ui| {
                    ui.strong(format!("下载草稿 · {}", text(s, "title")));
                    ui.weak(format!(
                        "已读 {} 帖，已选 {} 帖",
                        n(&p["posts"]),
                        n(&p["selected"])
                    ));
                    if ui.button("回到选帖").clicked() {
                        api.resume_scan(text(s, "id"))
                    }
                    if text(s, "id") == api.active_scan {
                        ui.weak("编辑中，返回来源后可丢弃");
                    } else if ui.link("丢弃草稿").clicked() {
                        self.confirm = Some((
                            "丢弃下载草稿".into(),
                            "仅清除本次选帖进度，保留下载任务和已保存的文件。".into(),
                            json!({"action":"forgetScan","id":s["id"]}),
                        ));
                    }
                });
            }
            self.scans = scans;
        }
        let issues = std::mem::take(&mut self.issues);
        let problems: Vec<_> = rows(&issues["items"])
            .iter()
            .filter(|s| {
                (self.scope.is_empty() || self.scope == text(s, "id"))
                    && search_matches(
                        &format!(
                            "{} {} {}",
                            text(s, "name"),
                            text(s, "source"),
                            text(s, "channelTitle")
                        ),
                        &self.query,
                    )
            })
            .collect();
        ui.horizontal_wrapped(|ui| {
            for (i, (value, label)) in FILTERS.iter().enumerate() {
                let extra = if matches!(*value, "attention" | "all") {
                    problems.len()
                } else {
                    0
                };
                let count = n(&page["counts"][*value]) as usize + extra;
                let name = if page.is_null() {
                    label.to_string()
                } else {
                    format!("{label}  {count}")
                };
                if ui.selectable_label(i == self.filter, name).clicked() {
                    self.filter = i;
                    self.reset(0);
                }
            }
        });
        ui.add_space(10.);
        let mut any = false;
        if matches!(FILTERS[self.filter].0, "all" | "attention") {
            for issue in problems {
                any = true;
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        format!("{} · {}", text(issue, "name"), text(issue, "issue")),
                    );
                    if ui.link("查看订阅").clicked() {
                        api.show_rule(text(issue, "id"));
                    }
                });
            }
        }
        self.issues = issues;
        for t in rows(&page["items"]) {
            any = true;
            ui.push_id(text(t, "id"), |ui| {
                Frame::group(ui.style())
                    .inner_margin(12)
                    .corner_radius(10)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        self.batch_row(ui, api, t);
                    });
                ui.add_space(4.);
            });
        }
        if !any && !page.is_null() {
            ui.add_space(38.);
            ui.vertical_centered(|ui| {
                if self.query.is_empty() && self.filter == 0 {
                    ui.heading("暂无下载任务");
                    ui.weak("单次下载和订阅发现的新文件都会列在这里。");
                } else {
                    ui.heading("没有符合条件的任务");
                    if ui.button("清除筛选").clicked() {
                        self.filter = 0;
                        self.query.clear();
                        self.reset(0);
                    }
                }
            });
        }
        if let Some(start) = pages(ui, self.offset, n(&page["total"]) as usize, PAGE) {
            self.reset(start);
        }
    }
    pub(super) fn ui(&mut self, ui: &mut Ui, api: &mut Api) {
        self.poll(ui, api);
        let detail = !self.detail.id.is_empty();
        let waiting = self.action.is_some();
        let view = self.request();
        ui.add_enabled_ui(!waiting, |ui| {
            ui.horizontal_wrapped(|ui| {
                if detail {
                    if ui.button("返回任务").clicked() {
                        self.detail = Default::default();
                        self.reload();
                    }
                    ui.heading("批次详情");
                } else {
                    if !self.scope.is_empty() {
                        if ui.button("全部任务").clicked() {
                            self.for_rule("", "");
                        }
                        if !self.scope.is_empty() && ui.link("返回订阅").clicked() {
                            api.show_rule(&self.scope);
                        }
                    }
                    ui.heading(if self.scope.is_empty() {
                        "下载任务".into()
                    } else {
                        format!("{} · 下载记录", self.scope_name)
                    });
                    if ui
                        .add(
                            TextEdit::singleline(&mut self.query)
                                .hint_text("搜索任务、来源或目录")
                                .desired_width(206.),
                        )
                        .changed()
                    {
                        self.reset(0);
                        self.due = Some(Instant::now() + Duration::from_millis(220));
                    }
                }
                if !self.detail.editing() && ui.button("刷新").clicked() {
                    self.error.clear();
                    self.due = None;
                }
                if !detail && self.scope.is_empty() {
                    if self.page["canRestore"] == true {
                        if ui.button("恢复上次暂停").clicked() {
                            self.confirm = Some((
                                "恢复上次暂停".into(),
                                "只恢复上次批量暂停后未手动更改的下载、订阅和选帖进度。".into(),
                                json!({"action":"restoreAll"}),
                            ));
                        }
                    } else if ui.button("暂停全部").clicked() {
                        self.run(api, json!({"action":"pauseScope"}));
                    }
                }
            });
        });
        if view != self.request() {
            ui.ctx().request_repaint();
            return;
        }
        ui.add_space(8.);
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        }
        if waiting || (self.page.is_null() && api.busy("tasks.page")) {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(if waiting {
                    "正在处理…"
                } else {
                    "正在读取…"
                });
            });
        }
        let page = std::mem::take(&mut self.page);
        let scroll_id = (
            "downloads",
            self.detail.id.clone(),
            self.offset,
            self.detail.offset,
            self.filter,
        );
        ScrollArea::vertical()
            .id_salt(scroll_id)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_enabled_ui(!waiting, |ui| {
                    if detail {
                        if !page.is_null() {
                            self.show_detail(ui, api, &page);
                        }
                    } else {
                        self.overview(ui, api, &page);
                    }
                });
            });
        if self.page.is_null() && view == self.request() {
            self.page = page;
        }
        if let Some((title, note, req)) = self.confirm.take() {
            let mut accept = false;
            let mut cancel = false;
            let modal = egui::Modal::new("confirm_task".into()).show(ui.ctx(), |ui| {
                ui.set_width(390.);
                ui.heading(&title);
                ui.label(note.as_str());
                ui.add_space(10.);
                ui.horizontal(|ui| {
                    cancel = ui.button("取消").clicked();
                    accept = ui.button(RichText::new("确认").strong()).clicked();
                });
            });
            if accept {
                self.run(api, req);
            } else if !cancel && !modal.should_close() {
                self.confirm = Some((title, note, req));
            }
        }
        if !self.detail.editing() && !api.busy("tasks.page") && !waiting && self.confirm.is_none() {
            ui.ctx().request_repaint_after(
                self.due
                    .map(|t| t.saturating_duration_since(Instant::now()))
                    .unwrap_or_default(),
            );
        }
    }
}
