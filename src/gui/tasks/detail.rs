use super::*;
use crate::gui::{directory, library::telegram};

#[derive(Default)]
pub(super) struct Detail {
    pub(super) id: String,
    pub(super) offset: usize,
    pub(super) source: V,
    pub(super) repair: bool,
    pub(super) relocate: bool,
    prior: Vec<(String, usize)>,
    entry: String,
    dir: String,
    restart: bool,
}

impl Detail {
    pub(super) fn new(id: &str) -> Self {
        Self {
            id: id.into(),
            ..Default::default()
        }
    }
    pub(super) fn editing(&self) -> bool {
        self.relocate || self.repair || self.source.is_object()
    }
}

impl Tasks {
    pub(super) fn check_relocation(&mut self, v: V) {
        let t = &self.page;
        if !self.detail.relocate || t["state"] != "paused" || self.detail.id != text(t, "id") {
            return;
        }
        let dir = self.detail.dir.trim();
        let partial = n(&t["partialBytes"]);
        let restart = partial > 0 && self.detail.restart;
        let note = if restart {
            "未完成的文件将从头下载。".to_owned()
        } else if partial > n(&v["freeBytes"]) {
            self.error = format!("新目录空间不足。复制断点至少需要 {}。", bytes(partial));
            return;
        } else if partial > 0 {
            format!("将校验并复制 {} 的断点。", bytes(partial))
        } else {
            String::new()
        };
        self.confirm = Some((
            "更换本批保存目录".into(),
            format!(
                "新目录为 {dir}，可用空间 {}。{note} 原目录保留已下载文件和临时文件，任务仍保持暂停。",
                bytes(n(&v["freeBytes"]))
            ),
            json!({"action":"taskAction","op":"relocate","id":t["id"],"revision":t["revision"],"dir":dir,"restartPartial":restart}),
        ));
    }
    fn move_folder(&mut self, ui: &mut Ui, api: &mut Api, t: &V) {
        ui.strong("新的保存目录");
        directory(ui, &mut self.detail.dir);
        ui.weak("仅影响本批未完成的文件。已保存文件和订阅默认目录保持不变。");
        if n(&t["partialBytes"]) > 0 {
            ui.checkbox(&mut self.detail.restart, "无法读取断点，从头下载未完成文件");
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("取消修改").clicked() {
                self.detail.relocate = false;
                self.error.clear();
            }
            if ui.button("检查并更换").clicked() {
                let dir = self.detail.dir.trim();
                if dir.is_empty() || dir == text(t, "dir") {
                    self.error = "请填写与原目录不同的完整路径。".into()
                } else {
                    self.run(api, json!({"action":"checkDir","dir":dir}));
                }
            }
        });
    }
    fn repair(&mut self, ui: &mut Ui, api: &mut Api, t: &V) {
        ui.heading("补充原机器人入口");
        ui.strong(text(t, "title"));
        ui.label("填写带资源编号的原机器人链接。保存只核对来源，重新请求前会再次确认。");
        ui.add(
            TextEdit::singleline(&mut self.detail.entry)
                .password(true)
                .hint_text("https://t.me/原机器人?start=资源编号")
                .desired_width(460.),
        );
        ui.horizontal_wrapped(|ui|{
            if ui.button("取消").clicked(){
                self.detail.repair=false;
                self.detail.entry.clear();
                self.reload();
            }
            if ui.add_enabled(!self.detail.entry.trim().is_empty(),Button::new("核对并保存")).clicked(){
                self.run(api,json!({"action":"taskAction","op":"repair","id":t["id"],"entry":self.detail.entry.trim()}));
            }
        });
    }
    fn source(&mut self, ui: &mut Ui, api: &mut Api) {
        if ui.button("返回文件清单").clicked() {
            self.detail.source = V::Null;
            return;
        }
        let p = &self.detail.source;
        ui.heading(text(p, "channelTitle"));
        ui.weak(when(&p["date"]));
        ui.label(if text(p, "text").is_empty() {
            text(p, "title")
        } else {
            text(p, "text")
        });
        if p["complete"] != true {
            ui.colored_label(ui.visuals().warn_fg_color, text(p, "warning"));
        }
        for m in rows(&p["main"]) {
            ui.label(format!("{}   {}", text(m, "name"), bytes(n(&m["size"]))));
        }
        telegram(ui, api, p, None, "在 Telegram 打开原帖");
    }
    fn task_controls(&mut self, ui: &mut Ui, api: &mut Api, t: &V) {
        ui.horizontal_wrapped(|ui| {
            self.action_button(ui, api, t);
            let state = text(t, "state");
            let id = &t["id"];
            if state == "paused" && ui.button("更换保存目录").clicked() {
                self.detail.relocate = true;
                self.detail.dir = text(t, "dir").into();
                self.detail.restart = false;
            }
            if t["ruleId"].is_string()
                && t["ruleHeld"] != true
                && ui.button("打开对应订阅").clicked()
            {
                api.show_rule(text(t, "ruleId"));
            }
            if t["ruleId"].is_string()
                && t["manual"] != true
                && matches!(state, "paused" | "attention")
                && ui.button("转为手动处理").clicked()
            {
                self.confirm = Some((
                    "将此批转为手动".into(),
                    "转为手动后会保留断点，此批不再随订阅启停。订阅仍会发现新内容。".into(),
                    json!({"action":"taskAction","op":"manual","id":id}),
                ));
            }
            if !t["ruleId"].is_string() && state == "paused" && ui.button("移除任务").clicked()
            {
                self.confirm = Some((
                    "移除任务".into(),
                    format!(
                        "将移除「{}」及未完成部分，保留已保存的文件和去重记录。",
                        text(t, "title")
                    ),
                    json!({"action":"taskAction","op":"remove","id":id}),
                ));
            }
            if t["bot"] == true
                && matches!(state, "paused" | "attention")
                && (t["needsEntry"] != true || t["hasEntry"] == true)
                && ui.button("更换原资源入口").clicked()
            {
                self.detail.repair = true;
            }
            if matches!(state, "space" | "attention") && ui.button("暂停本批").clicked() {
                self.run(api, json!({"action":"taskAction","op":"pause","id":id}));
            }
        });
    }
    fn file(&mut self, ui: &mut Ui, api: &mut Api, id: &str, f: &V) {
        let state = text(f, "state");
        let done = matches!(state, "completed" | "skipped");
        let local = text(f, "local");
        let file_id = &f["id"];
        ui.horizontal_wrapped(|ui| {
            ui.strong(text(f, "name"));
            ui.colored_label(color(ui, state), state_name(state));
            let size = bytes(n(&f["size"]));
            if !done && n(&f["bytes"]) > 0 {
                ui.label(format!("已写入 {} / {size}", bytes(n(&f["bytes"]))));
            } else {
                ui.weak(size);
            }
        });
        if !text(f, "path").is_empty() {
            ui.weak(text(f, "path"));
        }
        let warning = match local {
            "offline" => "位置不可访问，请检查磁盘和权限。",
            "invalid" => "文件已变化，已保留原文件，请核对。",
            "missing" => "原位置缺少文件。",
            _ => text(f, "issue"),
        };
        if !warning.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, warning);
        }
        ui.horizontal_wrapped(|ui| {
            if f["hasSource"] == true && ui.link("查看原帖").clicked() {
                self.run(
                    api,
                    json!({"action":"taskAction","op":"source","id":id,"fileId":file_id}),
                );
            }
            if let Some(replacement) = f["replacementId"].as_str() {
                if ui.link("查看补下载").clicked() {
                    self.detail.prior.push((id.into(), self.detail.offset));
                    self.detail.id = replacement.into();
                    self.detail.offset = 0;
                    self.reload();
                }
            } else if local == "missing" && ui.link("补下载此文件").clicked() {
                self.confirm = Some((
                    "仅补下载此文件".into(),
                    format!(
                        "将核对原消息并单独保存到 {}。其他文件不重下，同名时另存。",
                        text(f, "path")
                    ),
                    json!({"action":"taskAction","op":"redownload","id":id,"fileId":file_id}),
                ));
            }
            if done
                && !text(f, "path").is_empty()
                && matches!(local, "saved" | "")
                && ui.link("查看位置").clicked()
            {
                self.run(api, json!({"action":"locate","id":file_id,"taskId":id}));
            }
        });
    }
    pub(super) fn show_detail(&mut self, ui: &mut Ui, api: &mut Api, t: &V) {
        if self.detail.repair {
            return self.repair(ui, api, t);
        }
        if self.detail.source.is_object() {
            return self.source(ui, api);
        }
        if !self.detail.prior.is_empty()
            && ui.button("返回原任务").clicked()
            && let Some((id, offset)) = self.detail.prior.pop()
        {
            self.detail.id = id;
            self.detail.offset = offset;
            self.reload();
            return;
        }
        Frame::group(ui.style())
            .inner_margin(14)
            .corner_radius(10)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.heading(text(t, "title"));
                    ui.colored_label(color(ui, text(t, "state")), state_name(text(t, "state")));
                    ui.weak(text(t, "source"));
                });
                bar(ui, t);
                ui.label(format!("保存到   {}", text(t, "dir")));
                ui.weak(if t["dup"] == "keep" {
                    "重复文件另存"
                } else {
                    "跳过已下载的文件"
                });
                if n(&t["partialBytes"]) > 0 {
                    ui.label(format!(
                        "已保留 {} 的断点，继续时会先校验。",
                        bytes(n(&t["partialBytes"]))
                    ));
                }
                if !text(t, "issue").is_empty() {
                    ui.colored_label(ui.visuals().warn_fg_color, text(t, "issue"));
                }
                ui.add_space(8.);
                if self.detail.relocate {
                    self.move_folder(ui, api, t);
                } else {
                    self.task_controls(ui, api, t);
                }
            });
        if self.detail.editing() {
            return;
        }
        ui.add_space(12.);
        ui.strong(format!("文件清单   {} 项", n(&t["totalFiles"])));
        for f in rows(&t["files"]) {
            ui.separator();
            ui.push_id(text(f, "id"), |ui| self.file(ui, api, text(t, "id"), f));
        }
        if let Some(start) = pages(ui, self.detail.offset, n(&t["totalFiles"]) as usize, PAGE) {
            self.detail.offset = start;
            self.reload();
        }
    }
}
