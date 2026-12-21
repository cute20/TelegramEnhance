//! Read-only matching. Keep one page of posts and re-read prior pages by cursor.
use super::*;
use crate::{
    app::{next_cursor, now},
    gui::library::telegram,
    rules::matches_filter,
};

pub(super) struct Preview {
    rule: Rule,
    since: i64,
    request: Option<V>,
    cursors: Vec<String>,
    page: Option<usize>,
    next: String,
    posts: Vec<V>,
    selected: Option<usize>,
    comments: Vec<V>,
    more: String,
    absent: bool,
    error: String,
}

impl Preview {
    pub(super) fn new(rule: Rule) -> Self {
        let since = if rule.kind == "channel" && rule.range == "month" {
            if rule.since > 0 {
                rule.since
            } else {
                (now() + 28800) / 86400 * 86400 - 28800 - 29 * 86400
            }
        } else {
            0
        };
        Self {
            rule,
            since,
            request: None,
            cursors: vec!["".into()],
            page: None,
            next: String::new(),
            posts: vec![],
            selected: None,
            comments: vec![],
            more: String::new(),
            absent: false,
            error: String::new(),
        }
    }
    fn send(&mut self, api: &mut Api, req: V) {
        if api.send("rules.preview", req.clone()) {
            self.request = Some(req);
            self.error.clear();
        }
    }
    fn fetch(&mut self, api: &mut Api, index: usize) {
        let r = &self.rule;
        if r.kind == "post" {
            let req = if r.post_id.is_empty() || r.chat_id.is_empty() {
                json!({"action":"post","source":r.source})
            } else {
                json!({"action":"post","chatId":r.chat_id,"messageId":r.post_id})
            };
            self.send(api, req);
        } else if r.chat_id.is_empty() {
            self.send(api, json!({"action":"resolve","source":r.source}));
        } else if let Some(cursor) = self.cursors.get(index) {
            self.send(
                api,
                json!({"action":"history","chatId":r.chat_id,"cursor":cursor,"pageIndex":index}),
            );
        }
    }
    pub(super) fn receive(&mut self, api: &mut Api, result: Result<V, String>) {
        let Some(req) = self.request.take() else {
            return;
        };
        if let Err(e) = result.and_then(|v| self.apply(api, &req, v)) {
            self.error = e;
        }
    }
    fn apply(&mut self, api: &mut Api, req: &V, v: V) -> Result<(), String> {
        match text(req, "action") {
            "resolve" => {
                let id = text(&v, "id");
                if id.is_empty() {
                    return Err("未能确认频道。".into());
                }
                self.rule.chat_id = id.into();
                self.rule.channel_title = text(&v, "title").into();
                self.fetch(api, 0);
                return Ok(());
            }
            "post" => {
                let r = &self.rule;
                if (!r.chat_id.is_empty() && r.chat_id != text(&v, "chatId"))
                    || (!r.post_id.is_empty() && r.post_id != text(&v, "messageId"))
                    || (!r.post_key.is_empty() && r.post_key != text(&v, "id"))
                {
                    return Err("主帖或相册身份已变化，已停止读取。".into());
                }
                self.rule.channel_title = text(&v, "channelTitle").into();
                self.page = Some(0);
                self.posts = vec![v];
            }
            "history" => {
                if self.rule.chat_id != text(&v["channel"], "id")
                    || rows(&v["items"])
                        .iter()
                        .any(|p| text(p, "chatId") != self.rule.chat_id)
                {
                    return Err("频道身份已变化，请核对订阅。".into());
                }
                let index = n(&req["pageIndex"]) as usize;
                let mut next = next_cursor(&v, text(req, "cursor")).map_err(|e| e.to_string())?;
                if self.since > 0
                    && rows(&v["items"])
                        .iter()
                        .any(|p| n(&p["date"]) > 0 && n(&p["date"]) < self.since as u64)
                {
                    next.clear();
                }
                self.cursors.truncate(index + 1);
                if !next.is_empty() {
                    if self.cursors.contains(&next) {
                        return Err("频道游标重复，请重试。".into());
                    }
                    self.cursors.push(next.clone());
                }
                self.rule.channel_title = text(&v["channel"], "title").into();
                self.next = next;
                self.page = Some(index);
                self.posts = rows(&v["items"])
                    .iter()
                    .filter(|p| {
                        n(&p["date"]) >= self.since as u64
                            && matches_filter(text(p, "text"), &self.rule.filter)
                            && (!self.rule.comments.is_empty()
                                || p["complete"] != true
                                || rows(&p["main"])
                                    .iter()
                                    .any(|f| included(&self.rule.main, f)))
                    })
                    .cloned()
                    .collect();
            }
            "comments" => {
                let next = next_cursor(&v, text(req, "cursor")).map_err(|e| e.to_string())?;
                if v["hasDiscussion"] != true && !text(req, "cursor").is_empty() {
                    return Err("无法确认评论范围。".into());
                }
                self.absent = v["hasDiscussion"] != true;
                for file in rows(&v["items"]) {
                    if included(&self.rule.comments, file)
                        && !self.comments.iter().any(|f| f["id"] == file["id"])
                    {
                        self.comments.push(file.clone());
                    }
                }
                self.more = next;
                return Ok(());
            }
            _ => return Err("预览已失效，请重新打开。".into()),
        }
        self.selected = None;
        self.comments.clear();
        Ok(())
    }
    fn comments(&mut self, api: &mut Api) {
        if let Some(i) = self.selected {
            self.send(
                api,
                json!({"action":"comments","post":self.posts[i],"cursor":self.more}),
            );
        }
    }
    pub(super) fn ui(&mut self, ui: &mut Ui, api: &mut Api) -> bool {
        if self.page.is_none() && self.error.is_empty() && !api.busy("rules.preview") {
            self.fetch(api, 0);
        }
        let busy = api.busy("rules.preview");
        let mut close = false;
        ui.horizontal_wrapped(|ui| {
            close = ui.button("返回").clicked();
            ui.heading("匹配预览");
            ui.label(&self.rule.channel_title);
            if busy {
                ui.spinner();
            }
        });
        ui.weak(format!(
            "{} · {}。只读预览，不改变订阅进度或创建下载。",
            range(&self.rule),
            media(&self.rule)
        ));
        if self.rule.range == "new" || self.rule.future_only {
            ui.weak("历史内容仅用于核对筛选条件，实际跟踪以启用起点为准。");
        }
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
            if self.page.is_none() && ui.button("重新读取").clicked() {
                self.fetch(api, 0);
            }
        }
        let Some(page) = self.page else { return close };
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal_wrapped(|ui| {
                if page > 0 && ui.button("上一页").clicked() {
                    self.fetch(api, page - 1);
                }
                ui.strong(format!(
                    "第 {} 页   {} 条候选主帖",
                    page + 1,
                    self.posts.len()
                ));
                if !self.next.is_empty() {
                    if ui.button("下一页").clicked() {
                        self.fetch(api, page + 1);
                    }
                } else {
                    ui.weak("已读到范围末尾");
                }
            });
            ScrollArea::vertical()
                .id_salt(("matches", page))
                .show(ui, |ui| {
                    if self.posts.is_empty() {
                        ui.weak("本页暂无符合条件的主帖。");
                    }
                    let mut toggle = None;
                    let mut read = false;
                    for (i, post) in self.posts.iter().enumerate() {
                        let expanded = self.selected == Some(i);
                        let files = rows(&post["main"])
                            .iter()
                            .filter(|f| included(&self.rule.main, f))
                            .collect::<Vec<_>>();
                        ui.separator();
                        ui.strong(text(post, "title"));
                        ui.horizontal_wrapped(|ui| {
                            ui.weak(format!(
                                "{}    匹配主帖附件 {} 项",
                                when(&post["date"]),
                                files.len()
                            ));
                            telegram(ui, api, post, None, "打开原帖");
                            if ui
                                .button(if expanded {
                                    "收起文件"
                                } else {
                                    "查看匹配文件"
                                })
                                .clicked()
                            {
                                toggle = Some(i);
                            }
                        });
                        if post["complete"] != true {
                            ui.colored_label(ui.visuals().warn_fg_color, text(post, "warning"));
                        }
                        if expanded {
                            ui.indent(i, |ui| {
                                for file in files.into_iter().chain(self.comments.iter()) {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.label(text(file, "name"));
                                        ui.weak(format!(
                                            "{} · {}   {}",
                                            if file["zone"] == "comment" {
                                                "评论"
                                            } else {
                                                "主帖"
                                            },
                                            kind(text(file, "kind")),
                                            bytes(n(&file["size"]))
                                        ));
                                        telegram(ui, api, post, Some(file), "查看");
                                    });
                                }
                                if !self.rule.comments.is_empty() {
                                    if self.absent {
                                        ui.weak("暂无可读评论区。");
                                    } else {
                                        ui.weak(format!(
                                            "已匹配 {} 项评论文件",
                                            self.comments.len()
                                        ));
                                        if !self.more.is_empty() || !self.error.is_empty() {
                                            read = ui
                                                .button(if self.error.is_empty() {
                                                    "读取更多评论"
                                                } else {
                                                    "重试读取评论"
                                                })
                                                .clicked();
                                        }
                                    }
                                }
                            });
                        }
                    }
                    if let Some(i) = toggle {
                        self.selected = (self.selected != Some(i)).then_some(i);
                        self.comments.clear();
                        self.more.clear();
                        self.absent = false;
                        self.error.clear();
                        read = self.selected.is_some() && !self.rule.comments.is_empty();
                    }
                    if read {
                        self.comments(api);
                    }
                });
        });
        close
    }
}
fn included(list: &[String], file: &V) -> bool {
    list.iter().any(|k| k == text(file, "kind"))
}
