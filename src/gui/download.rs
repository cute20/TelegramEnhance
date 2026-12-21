//! One-shot downloads. Each user action advances at most one outstanding
//! request. Only a confirmed selection can reach create or a bot callback.
mod bot;
mod model;
#[cfg(test)]
mod tests;
mod view;

use super::Api;
use crate::app::{required, text};
use anyhow::{Context, Result, ensure};
use bot::Bot;
use model::{Bounds, History, Progress, Scan, Source};
use serde_json::{Value as V, json};
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Default, Clone, Copy, PartialEq, Eq, Hash)]
enum Step {
    #[default]
    Source,
    Posts,
    Files,
    Confirm,
    Restore,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Request {
    Channels,
    Resolve,
    History,
    Post,
    Replies(usize),
    Bot(&'static str),
    Save,
    Load,
    VerifySource,
    VerifyPost(usize),
    VerifyReplies(usize),
    CheckDir,
    Create,
    Lookup,
    Acknowledge,
    Forget,
}

#[derive(Default)]
pub(super) struct Download {
    initialized: bool,
    step: Step,
    scan: Scan,
    scan_id: String,
    bounds: Bounds,
    channels: V,
    choose_channel: bool,
    bot: Bot,
    filter: String,
    operation: String,
    estimate: V,
    active: Option<Request>,
    after_save: Option<Request>,
    new_source_after_save: bool,
    dirty: Option<Instant>,
    save_failed: bool,
    read_all: bool,
    resume_read: bool,
    stopping: bool,
    select_first: bool,
    restore_id: Option<String>,
    blocked_post: Option<usize>,
    verifying_post: V,
    verifying_replies: Progress,
    error: String,
    notice: String,
}

impl Download {
    fn selected(&self) -> Vec<&V> {
        self.scan
            .media(&self.bot.files)
            .into_iter()
            .filter(|f| self.scan.prepared.selected.contains(text(f, "id")))
            .collect()
    }
    fn source_title(&self) -> &str {
        if self.scan.form.kind == Source::Bot {
            text(&self.bot.page, "title")
        } else {
            text(&self.scan.read.channel, "title")
        }
    }
    fn task_title(&self) -> &str {
        if self.scan.read.selected.len() == 1
            && let Some(post) = self.scan.read.wanted().next()
        {
            return text(post, "title");
        }
        self.source_title()
    }
    fn channel_scan(&self) -> bool {
        self.scan.form.kind == Source::Channel
            && !self.scan_id.is_empty()
            && self.scan.read.channel.is_object()
    }
    fn partial(&self) -> bool {
        if self.scan.form.kind == Source::Bot {
            self.bot.waiting()
                || self.bot.page["hasNext"] == true
                || !text(&self.bot.page, "warning").is_empty()
        } else {
            self.scan.next_reply(0).is_some()
                || self.scan.read.wanted().any(|p| p["complete"] != true)
        }
    }
    fn issue(&mut self, api: &mut Api, request: Request) {
        if self.active.is_some() {
            return;
        }
        let form = &self.scan.form;
        let history = &self.scan.read;
        let input = match request {
            Request::Channels => json!({"action":"channels"}),
            Request::Resolve | Request::VerifySource => {
                json!({"action":"resolve","source":form.source})
            }
            Request::History => {
                json!({"action":"history","chatId":history.channel["id"],"cursor":history.cursor})
            }
            Request::Post => json!({"action":"post","source":form.source}),
            Request::Replies(i) => {
                let post = &history.posts[i];
                let progress = &self.scan.prepared.positions[text(post, "id")];
                json!({"action":"comments","post":post,"cursor":progress.cursor})
            }
            Request::Bot(step) => {
                json!({"action":"bot","source":form.source,"step":step,"token":self.bot.page["token"]})
            }
            Request::Load => json!({"action":"scans","id":self.scan_id,"kind":"download"}),
            Request::VerifyPost(i) => {
                json!({"action":"post","chatId":history.channel["id"],"messageId":history.posts[i]["messageId"]})
            }
            Request::VerifyReplies(_) => {
                json!({"action":"comments","post":self.verifying_post,"cursor":self.verifying_replies.cursor})
            }
            Request::Save => {
                let running = matches!(
                    self.after_save,
                    Some(Request::Replies(_) | Request::History)
                );
                let resume = std::mem::take(&mut self.resume_read);
                json!({"action":"saveScan","id":self.scan_id,"kind":"download",
                    "state":if running {"ready"}else{"paused"},"resume":running && resume,
                    "title":format!("下载 · {}",self.source_title()),"snapshot":self.scan})
            }
            Request::CheckDir => {
                json!({"action":"checkDir","dir":form.dir.trim(),"dup":form.dup,"media":self.selected()})
            }
            Request::Create => {
                let mut input = json!({"action":"create","operationId":self.operation,"trackResult":true,
                    "title":self.task_title(),"source":self.source_title(),"dir":form.dir.trim(),
                    "dup":form.dup,"media":self.selected()});
                if form.kind == Source::Bot {
                    let entry = self.bot.entry(form);
                    if !entry.is_empty() {
                        input["entry"] = json!(entry);
                    }
                }
                input
            }
            Request::Lookup => {
                json!({"action":"lookup","operationId":self.operation,"trackResult":true})
            }
            Request::Acknowledge => json!({"action":"acknowledge","operationId":self.operation}),
            Request::Forget => json!({"action":"forgetScan","id":self.scan_id}),
        };
        if api.send("dl.request", input) {
            self.active = Some(request);
        } else {
            self.error = "操作未发出，请稍后重试。".into();
        }
    }

    fn begin(&mut self, api: &mut Api) -> Result<()> {
        self.scan.form.normalise();
        self.bounds = self.scan.form.bounds()?;
        self.scan.read = History::default();
        self.scan.prepared = Default::default();
        self.scan_id.clear();
        self.dirty = None;
        self.stopping = false;
        self.read_all = false;
        self.notice.clear();
        self.error.clear();
        self.filter.clear();
        self.choose_channel = false;
        let next = match self.scan.form.kind {
            Source::Channel => Request::Resolve,
            Source::Post => Request::Post,
            Source::Bot => {
                self.bot.clear_page();
                Request::Bot("read")
            }
        };
        self.issue(api, next);
        Ok(())
    }

    fn mark_dirty(&mut self) {
        if self.channel_scan() {
            self.dirty = Some(Instant::now());
        }
    }
    fn continue_after_save(&mut self, api: &mut Api, next: Option<Request>) {
        if self.channel_scan() {
            self.dirty = None;
            self.save_failed = false;
            self.after_save = next;
            self.issue(api, Request::Save);
        } else if let Some(request) = next {
            self.issue(api, request)
        }
    }
    fn prepare(&mut self, api: &mut Api, all: bool) {
        self.step = Step::Files;
        self.stopping = false;
        self.resume_read = true;
        self.read_all = all;
        self.filter.clear();
        self.error.clear();
        self.notice.clear();
        self.select_first = self.scan.prepared.positions.is_empty();
        self.scan.retain_selection();
        for key in &self.scan.read.selected {
            let progress = self.scan.prepared.positions.entry(key.clone()).or_default();
            if self.scan.form.comments.is_empty() {
                progress.done = true;
            }
        }
        self.advance_replies(api, 0);
    }
    fn advance_replies(&mut self, api: &mut Api, start: usize) {
        let next = self.scan.next_reply(start).filter(|_| !self.stopping);
        if next.is_none() {
            self.finish_selection();
        }
        self.continue_after_save(api, next.map(Request::Replies));
    }
    fn finish_selection(&mut self) {
        if self.select_first {
            self.scan.prepared.selected = self
                .scan
                .media(&[])
                .iter()
                .map(|f| text(f, "id").to_owned())
                .collect();
            self.select_first = false;
        }
    }

    // The task list must not discard this draft while this editor can still
    // write to it, including during restore and between background reads.
    pub(super) fn active_scan(&self) -> &str {
        &self.scan_id
    }
    pub(super) fn flush_draft(&mut self, api: &mut Api) -> bool {
        if self.dirty.is_some() && self.active.is_none() && self.operation.is_empty() {
            self.continue_after_save(api, None);
        }
        self.active == Some(Request::Save)
    }
    pub(super) fn resume_scan(&mut self, id: &str) {
        if id.is_empty() || (id == self.scan_id && self.step != Step::Restore) {
            return;
        }
        if self.active.is_some() || !self.operation.is_empty() || self.save_failed {
            if id != self.scan_id {
                self.notice = "请先完成当前操作或返回来源，再继续其他草稿。".into();
            }
            return;
        }
        self.restore_id = Some(id.to_owned());
    }
    fn restore(&mut self, api: &mut Api, mut reply: V) -> Result<()> {
        ensure!(
            reply["items"][0]["id"] == self.scan_id,
            "未找到这份选帖记录。"
        );
        let scan: Scan = serde_json::from_value(reply["items"][0]["snapshot"].take())
            .context("选帖记录不完整，请重新预览频道。")?;
        ensure!(
            scan.form.kind == Source::Channel
                && scan.read.source == scan.form.source
                && scan.read.channel["id"].is_string(),
            "无法核对原频道。"
        );
        self.bounds = scan.form.bounds()?;
        self.scan = scan;
        self.issue(api, Request::VerifySource);
        Ok(())
    }
    fn verify_next(&mut self, api: &mut Api, start: usize) {
        if let Some(i) = self.scan.read.next_wanted(start) {
            self.issue(api, Request::VerifyPost(i));
        } else {
            self.scan.retain_selection();
            self.step = if self.scan.prepared.positions.is_empty() {
                Step::Posts
            } else {
                Step::Files
            };
            self.notice = format!(
                "已核对选帖，保留 {} 项原有选择。新增或更换的文件请重新勾选。",
                self.scan.prepared.selected.len()
            );
            self.continue_after_save(api, None);
        }
    }
    fn skip_unverified(&mut self, api: &mut Api) {
        let Some(index) = self.blocked_post.take() else {
            return;
        };
        self.error.clear();
        let post = self.scan.read.posts.remove(index);
        self.scan.read.selected.remove(text(&post, "id"));
        self.verifying_post = V::Null;
        self.verifying_replies = Progress::default();
        self.verify_next(api, index);
    }
    fn verify_post(&mut self, api: &mut Api, index: usize, post: V) -> Result<()> {
        let key = required(&post, "id")?;
        ensure!(
            self.scan.read.posts[index]["id"] == key
                && self.scan.read.channel["id"] == post["chatId"]
                && post["complete"] == true,
            "无法确认主帖或相册完整性，已保留原进度。"
        );
        self.verifying_replies = Progress::default();
        if !self.bounds.accepts(&post, &self.scan.form.filter) {
            self.scan.read.selected.remove(key);
        } else if let Some(previous) = self.scan.prepared.positions.get(key)
            && previous.pages > 0
            && !self.scan.form.comments.is_empty()
        {
            self.verifying_replies.thread = previous.thread.clone();
            self.verifying_post = post;
            self.issue(api, Request::VerifyReplies(index));
            return Ok(());
        }
        self.scan.replace_verified(
            index,
            post,
            Progress {
                done: self.scan.form.comments.is_empty(),
                ..Default::default()
            },
        );
        self.verify_next(api, index + 1);
        Ok(())
    }
    fn verified_page(&mut self, api: &mut Api, index: usize, page: V) -> Result<()> {
        self.verifying_replies
            .append(page, &self.scan.form.comments)?;
        let previous = &self.scan.prepared.positions[text(&self.verifying_post, "id")];
        if self.verifying_replies.covers(previous) {
            self.scan.replace_verified(
                index,
                self.verifying_post.take(),
                std::mem::take(&mut self.verifying_replies),
            );
            self.verify_next(api, index + 1);
        } else {
            self.issue(api, Request::VerifyReplies(index));
        }
        Ok(())
    }

    fn created(&mut self, api: &mut Api) {
        if self.channel_scan() {
            self.issue(api, Request::Forget);
        } else {
            self.finish(api)
        }
    }
    fn finish(&mut self, api: &mut Api) {
        *self = Self::default();
        api.notify("已确认下载任务，可在下载任务中查看进度。");
        api.show_tasks();
    }

    fn receive(&mut self, api: &mut Api, request: Request, mut reply: V) -> Result<()> {
        match request {
            Request::Channels => {
                self.channels = reply;
                self.choose_channel = true;
            }
            Request::Resolve => {
                required(&reply, "id")?;
                self.scan.read.source = self.scan.form.source.clone();
                self.scan.read.channel = reply;
                self.scan_id = Uuid::new_v4().to_string();
                self.step = Step::Posts;
                if !self.stopping {
                    self.issue(api, Request::History)
                }
            }
            Request::History => {
                self.scan.read.append(&mut reply, &self.bounds)?;
                let next = (self.read_all && !self.stopping && !self.scan.read.done)
                    .then_some(Request::History);
                self.continue_after_save(api, next);
            }
            Request::Post => {
                required(&reply, "id")?;
                self.scan.read = History::single(reply);
                self.prepare(api, false)
            }
            Request::Replies(i) => {
                let post = &self.scan.read.posts[i];
                let replies = self
                    .scan
                    .prepared
                    .positions
                    .get_mut(text(post, "id"))
                    .context("帖子已改变，请重新选择。")?;
                replies.append(reply, &self.scan.form.comments)?;
                self.advance_replies(api, if self.read_all { i } else { i + 1 });
            }
            Request::Save => {
                if std::mem::take(&mut self.new_source_after_save) {
                    self.back_to_source(api);
                } else if let Some(next) = self.after_save.take() {
                    if matches!(next, Request::History | Request::Replies(_))
                        && (self.stopping || reply["paused"] == true)
                    {
                        self.finish_selection();
                        self.stopping = false;
                        self.notice = "已停止，选帖进度已保留。".into();
                        self.continue_after_save(api, None);
                    } else {
                        self.issue(api, next);
                    }
                }
            }
            Request::Bot(step) => {
                self.bot
                    .receive(reply, step, &mut self.scan.prepared.selected)?;
                self.step = Step::Files;
            }
            Request::Load => self.restore(api, reply)?,
            Request::VerifySource => {
                ensure!(
                    self.scan.read.channel["id"] == reply["id"],
                    "来源指向了其他频道，原进度未更改。"
                );
                self.scan.read.channel = reply;
                self.verify_next(api, 0);
            }
            Request::VerifyPost(i) => self.verify_post(api, i, reply)?,
            Request::VerifyReplies(i) => self.verified_page(api, i, reply)?,
            Request::CheckDir => {
                ensure!(
                    reply["estimate"].is_object(),
                    "保存位置检查不完整，请重新检查。"
                );
                self.estimate = reply;
                self.step = Step::Confirm;
            }
            Request::Create | Request::Lookup => {
                if request == Request::Lookup && reply["task"]["id"].is_null() {
                    self.operation.clear();
                    self.step = Step::Files;
                    return Ok(());
                }
                if reply["deliveryId"] == self.operation {
                    self.issue(api, Request::Acknowledge);
                } else {
                    self.created(api);
                }
            }
            Request::Acknowledge => self.created(api),
            Request::Forget => self.finish(api),
        }
        Ok(())
    }

    pub(super) fn poll(&mut self, api: &mut Api) {
        // Navigation and the tray may finish existing reads, but must not
        // trigger additional callbacks to a Telegram bot.
        self.bot.auto = false;
        self.bot.confirm = false;
        self.advance(api);
    }

    fn advance(&mut self, api: &mut Api) {
        if let Some(request) = self.active
            && let Some(response) = api.take("dl.request")
        {
            self.active = None;
            if self.step == Step::Restore && self.stopping {
                self.stopping = false;
                self.notice = "核对已停止，原选帖进度未修改。".into();
                return;
            }
            let result = response
                .map_err(anyhow::Error::msg)
                .and_then(|reply| self.receive(api, request, reply));
            if let Err(e) = result {
                self.error = e.to_string();
                match request {
                    Request::Bot(_) => self.bot.auto = false,
                    Request::VerifyPost(i) | Request::VerifyReplies(i) => {
                        self.blocked_post = Some(i);
                        self.error = format!(
                            "无法核对「{}」。{}",
                            text(&self.scan.read.posts[i], "title"),
                            self.error
                        );
                    }
                    Request::Replies(i) => {
                        self.error = format!(
                            "{} 的评论未读完。{}",
                            text(&self.scan.read.posts[i], "title"),
                            self.error
                        );
                        self.advance_replies(api, i + 1);
                    }
                    Request::History => {
                        self.finish_selection();
                        self.continue_after_save(api, None);
                    }
                    Request::Save => {
                        self.after_save = None;
                        self.new_source_after_save = false;
                        self.restore_id = None;
                        self.save_failed = true;
                        self.finish_selection();
                    }
                    Request::Create => self.issue(api, Request::Lookup),
                    Request::Acknowledge => self.created(api),
                    Request::Forget => {
                        self.finish(api);
                        api.notify("下载已确认，原选帖记录未能清理。");
                    }
                    _ => {}
                }
            }
        }
        if self.active.is_some() || !self.operation.is_empty() {
            return;
        }
        if self.dirty.is_some() && self.restore_id.is_some() {
            self.continue_after_save(api, None);
        } else if let Some(id) = self.restore_id.take() {
            *self = Self {
                step: Step::Restore,
                scan_id: id,
                initialized: true,
                ..Self::default()
            };
            self.issue(api, Request::Load);
        } else if self
            .dirty
            .is_some_and(|t| t.elapsed() >= Duration::from_millis(350))
        {
            self.continue_after_save(api, None);
        }
    }
}
