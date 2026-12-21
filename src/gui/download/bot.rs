use super::super::Api;
use super::model::{Form, same_file};
use super::{Download, Request};
use crate::app::{required, text};
use anyhow::{Context, Result, ensure};
use egui::Ui;
use serde_json::Value as V;
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

#[derive(Default)]
pub(super) struct Bot {
    pub page: V,
    pub files: Vec<V>,
    pub recovery: String,
    pub confirm: bool,
    pub auto: bool,
    confirm_all: bool,
    uncertain: bool,
    ready_at: Option<Instant>,
    changed: bool,
}

impl Bot {
    pub fn entry<'a>(&'a self, form: &'a Form) -> &'a str {
        if form.source.contains("?start=") {
            &form.source
        } else {
            self.recovery.trim()
        }
    }
    pub fn clear_page(&mut self) {
        *self = Self {
            recovery: std::mem::take(&mut self.recovery),
            ..Self::default()
        };
    }
    pub fn waiting(&self) -> bool {
        self.uncertain || self.page["waiting"] == true
    }
    fn quarantine(&mut self, selected: &mut HashSet<String>) {
        self.confirm = false;
        self.uncertain = true;
        let control = text(&self.page, "controlMessageId");
        if !control.is_empty() {
            for m in &self.files {
                if text(m, "messageId") == control {
                    selected.remove(text(m, "id"));
                }
            }
        }
    }
    pub fn receive(
        &mut self,
        mut page: V,
        step: &str,
        selected: &mut HashSet<String>,
    ) -> Result<()> {
        required(&page, "botId")?;
        ensure!(
            step == "read" || self.page["botId"] == page["botId"],
            "机器人身份已改变，请重新核对来源。"
        );
        if page["waiting"] != true {
            let mut replaced = HashSet::new();
            if let Some(id) = page["replacedMessageId"].as_str() {
                replaced.insert(id.to_owned());
            }
            let items = page["items"].as_array_mut().context("机器人回复不完整。")?;
            let incoming: HashMap<_, _> = items.iter().map(|m| (text(m, "id"), m)).collect();
            for old in &self.files {
                if incoming
                    .get(text(old, "id"))
                    .is_some_and(|next| !same_file(old, next))
                {
                    replaced.insert(text(old, "messageId").to_owned());
                }
            }
            self.changed = !replaced.is_empty();
            self.files.retain(|m| {
                if !replaced.contains(text(m, "messageId")) {
                    return true;
                }
                selected.remove(text(m, "id"));
                false
            });
            let mut known: HashSet<_> = self
                .files
                .iter()
                .map(|m| text(m, "id").to_owned())
                .collect();
            self.files.extend(
                items
                    .drain(..)
                    .filter(|m| known.insert(text(m, "id").to_owned())),
            );
        }
        self.uncertain = false;
        if self.changed
            || page["timedOut"] == true
            || (page["waiting"] != true
                && (page["hasNext"] != true || !text(&page, "warning").is_empty()))
        {
            self.auto = false;
        }
        self.ready_at = Instant::now().checked_add(
            Duration::from_secs(page["waitSeconds"].as_u64().unwrap_or_default())
                .max(Duration::from_millis(300)),
        );
        self.page = page;
        Ok(())
    }
}

impl Download {
    fn request_next(&mut self, api: &mut Api) {
        self.error.clear();
        self.bot.quarantine(&mut self.scan.prepared.selected);
        self.issue(api, Request::Bot("next"));
    }

    pub(super) fn bot_ui(&mut self, ui: &mut Ui, api: &mut Api) {
        let warning = text(&self.bot.page, "warning");
        if !warning.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, warning);
        }
        if self.bot.changed {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "机器人更换了原消息的文件，已移除旧选择。请核对当前文件。",
            );
        }
        if !self.bot.waiting() && self.bot.page["hasNext"] != true {
            return;
        }
        if self.active.is_some() {
            return;
        }
        if self.bot.auto && ui.button("停止自动翻页").clicked() {
            self.bot.auto = false;
            return;
        }
        let left = self
            .bot
            .ready_at
            .map(|t| t.saturating_duration_since(Instant::now()))
            .unwrap_or_default();
        if !left.is_zero() {
            ui.weak(format!(
                "{} 秒后可{}",
                left.as_secs() + 1,
                if self.bot.waiting() {
                    "核对回复"
                } else {
                    "翻页"
                }
            ));
            ui.ctx()
                .request_repaint_after(left.min(Duration::from_secs(1)));
        } else if self.bot.auto {
            if self.bot.waiting() {
                self.issue(api, Request::Bot("check"));
            } else {
                self.request_next(api);
            }
        } else if self.bot.waiting() {
            if ui.button("核对本次回复").clicked() {
                self.error.clear();
                self.issue(api, Request::Bot("check"));
            }
        } else if self.bot.confirm {
            ui.checkbox(&mut self.bot.confirm_all, "自动请求后续页面，直到末页");
            ui.horizontal_wrapped(|ui| {
                let label = if self.bot.confirm_all {
                    ui.label("将逐页请求原机器人。切换页面、窗口失去焦点或文件被替换时停止。");
                    "允许自动翻页"
                } else {
                    ui.label("将向原机器人发送一次翻页请求。");
                    "确认翻页"
                };
                if ui.button(label).clicked() {
                    self.bot.auto = self.bot.confirm_all;
                    self.request_next(api);
                }
                if ui.button("取消").clicked() {
                    self.bot.confirm = false;
                }
            });
        } else if ui.button("向机器人请求下一页").clicked() {
            self.bot.confirm = true;
            self.bot.confirm_all = false;
        }
    }
}
