use super::{
    Api, Nav, PAGE, Pictures, V, arr, links, n, pager, primary, telegram, text, viewer, when,
};
use egui::{self, Button, Label, ScrollArea, Ui, vec2};
use serde_json::json;
use std::collections::BTreeSet;
use uuid::Uuid;

const KEY: &str = "lib.collect";
const DRAFTS: &str = "lib.drafts";
enum Op {
    Channels,
    Resume,
    Channel,
    Single,
    History,
    Save,
    Checkpoint,
    Add,
    Check,
    Forget,
}
#[derive(Default)]
pub(super) struct Collector {
    pub(super) open: bool,
    drafts: V,
    channels: V,
    source: String,
    id: String,
    channel: V,
    posts: Vec<V>,
    cursor: V,
    done: bool,
    all: bool,
    offset: usize,
    expanded: Option<usize>,
    preview: Option<(usize, usize)>,
    zoom: bool,
    selected: BTreeSet<String>,
    imported: BTreeSet<String>,
    pending: Vec<String>,
    failures: Vec<V>,
    adding: bool,
    op: Option<Op>,
    error: String,
    discard: bool,
}

fn strings(v: &V) -> impl Iterator<Item = String> + '_ {
    arr(v).iter().filter_map(|s| s.as_str().map(str::to_owned))
}
impl Collector {
    pub(super) fn refresh_drafts(&self, api: &mut Api) {
        api.send(
            DRAFTS,
            json!({"action":"scans","summary":true,"kind":"import"}),
        );
    }
    fn send(&mut self, api: &mut Api, op: Op, v: V) {
        if api.send(KEY, v) {
            self.op = Some(op);
            self.error.clear();
        }
    }
    fn close(&mut self, api: &mut Api) {
        *self = Self::default();
        self.refresh_drafts(api);
    }
    pub(super) fn buttons(&mut self, ui: &mut Ui, api: &mut Api) {
        if primary(ui, "＋ 预览频道或主帖").clicked() {
            self.open = true;
            self.refresh_drafts(api);
        }
        let drafts = arr(&self.drafts["items"]);
        if !drafts.is_empty() && ui.link(format!("收录草稿（{}）", drafts.len())).clicked() {
            self.open = true;
        }
    }
    fn history(&mut self, api: &mut Api) {
        self.send(
            api,
            Op::History,
            json!({"action":"history","chatId":self.channel["id"],"cursor":self.cursor}),
        );
    }
    fn save(&mut self, api: &mut Api, resume: bool) {
        if self.id.is_empty() {
            self.id = Uuid::new_v4().to_string();
        }
        if self.selected.is_empty() {
            self.send(api, Op::Forget, json!({"action":"forgetScan","id":self.id}));
            return;
        }
        let op = if self.adding {
            Op::Checkpoint
        } else {
            Op::Save
        };
        let source = links::parse(&self.source)
            .post
            .unwrap_or_else(|| text(&self.channel, "id").into());
        self.send(
            api,
            op,
            json!({"action":"saveScan","id":self.id,"title":self.channel["title"],
            "state":if self.adding{"ready"}else{"paused"},"resume":resume,"kind":"import",
            "snapshot":{"read":{"channel":self.channel,"source":source,"posts":self.posts,
                "cursor":self.cursor,"done":self.done,"selected":self.selected},
                "imported":self.imported,"unconfirmed":self.pending,"failures":self.failures}}),
        );
    }
    // Persist the next three IDs *before* importing. Lost replies can be
    // checked locally, without repeating a request to Telegram.
    fn batch(&mut self, api: &mut Api, resume: bool) {
        self.pending = self
            .posts
            .iter()
            .map(|p| text(p, "id"))
            .filter(|id| {
                self.selected.contains(*id) && !self.failures.iter().any(|f| f["id"] == *id)
            })
            .take(3)
            .map(str::to_owned)
            .collect();
        if self.pending.is_empty() {
            self.adding = false;
        }
        self.save(api, resume);
    }
    fn accept(&mut self, ids: Vec<String>) {
        for id in ids {
            self.selected.remove(&id);
            self.imported.insert(id);
        }
        self.pending.clear();
    }
    fn restore(&mut self, mut v: V) {
        let Some(s) = v["items"]
            .as_array_mut()
            .and_then(|items| items.first_mut())
            .filter(|s| {
                s["kind"] == "import"
                    && s["snapshot"]["read"]["channel"]["managed"] == true
                    && s["snapshot"]["read"]["posts"].is_array()
            })
        else {
            self.error = "草稿已变化，请返回资源库刷新。".into();
            return;
        };
        self.id = text(s, "id").to_owned();
        let snap = &mut s["snapshot"];
        self.imported = strings(&snap["imported"]).collect();
        self.pending = strings(&snap["unconfirmed"]).collect();
        self.failures = arr(&snap["failures"]).to_vec();
        let r = &mut snap["read"];
        self.channel = r["channel"].take();
        self.source = text(r, "source").to_owned();
        self.posts = r["posts"]
            .as_array_mut()
            .map(std::mem::take)
            .unwrap_or_default();
        self.cursor = r["cursor"].take();
        self.done = r["done"] == true;
        self.selected = strings(&r["selected"]).collect();
    }
    pub(super) fn poll(&mut self, api: &mut Api) -> bool {
        if let Some(r) = api.take(DRAFTS) {
            match r {
                Ok(v) => self.drafts = v,
                Err(e) => api.notify(e),
            }
        }
        let Some(reply) = api.take(KEY) else {
            return false;
        };
        let Some(op) = self.op.take() else {
            return false;
        };
        let mut v = match reply {
            Ok(v) => v,
            Err(e) => {
                self.error = e;
                self.adding = false;
                self.all = false;
                return false;
            }
        };
        match op {
            Op::Channels => self.channels = v,
            Op::Resume => self.restore(v),
            Op::Save if !self.failures.is_empty() && self.error.is_empty() => {
                api.notify(format!(
                    "{} 条主帖收录失败。选帖进度已保存，可从草稿重试。",
                    self.failures.len()
                ));
                self.close(api);
                return true;
            }
            Op::Forget | Op::Save => {
                self.close(api);
                return true;
            }
            Op::Channel => {
                self.channel = v;
                self.source = text(&self.channel, "id").to_owned();
                if self.channel["managed"] == true && self.all {
                    self.history(api);
                }
            }
            Op::Single => {
                self.channel =
                    json!({"id":v["chatId"],"title":v["channelTitle"],"managed":v["managed"]});
                self.posts = vec![v];
                self.done = true;
            }
            Op::History => {
                if v["channel"]["id"] != self.channel["id"]
                    || v["channel"]["managed"] != true
                    || arr(&v["items"])
                        .iter()
                        .any(|p| p["chatId"] != self.channel["id"])
                    || (v["done"] != true
                        && (!v["cursor"].is_string() || v["cursor"] == self.cursor))
                {
                    self.error = "本页的频道或读取位置已变化，请重新检查。".into();
                    self.all = false;
                    return false;
                }
                let mut seen: BTreeSet<_> = self
                    .posts
                    .iter()
                    .map(|p| text(p, "id").to_owned())
                    .collect();
                if let Some(posts) = v["items"].as_array_mut() {
                    self.posts.extend(
                        posts
                            .drain(..)
                            .filter(|p| seen.insert(text(p, "id").to_owned())),
                    );
                }
                self.done = v["done"] == true;
                self.cursor = v["cursor"].take();
                if self.all && !self.done {
                    self.history(api);
                }
            }
            Op::Checkpoint => {
                if v["paused"] == true || !self.adding {
                    self.pending.clear();
                    self.adding = false;
                    self.save(api, false);
                } else {
                    let posts: Vec<_> = self
                        .posts
                        .iter()
                        .filter(|p| self.pending.iter().any(|id| p["id"] == *id))
                        .collect();
                    let input = json!({"action":"import","posts":posts});
                    self.send(api, Op::Add, input);
                }
            }
            Op::Check => {
                self.accept(strings(&v["imported"]).collect());
                api.notify("已核对收录结果，尚未收录的主帖保留勾选。");
                if self.selected.is_empty() {
                    self.save(api, false);
                }
                return true;
            }
            Op::Add => {
                let failed = arr(&v["failed"]);
                if !v["added"].is_u64()
                    || !v["failed"].is_array()
                    || n(&v, "added") + failed.len() > self.pending.len()
                    || failed
                        .iter()
                        .any(|f| !self.pending.iter().any(|id| text(f, "id") == id))
                {
                    self.error = "收录结果不完整，请先核对。".into();
                    self.adding = false;
                    return false;
                }
                let ok = self
                    .pending
                    .iter()
                    .filter(|id| !failed.iter().any(|f| text(f, "id") == id.as_str()))
                    .cloned()
                    .collect();
                self.failures.extend_from_slice(failed);
                self.accept(ok);
                if self.selected.is_empty() {
                    api.notify(format!("已收录 {} 条主帖。", self.imported.len()));
                    self.adding = false;
                    self.save(api, false);
                } else if self.adding {
                    self.batch(api, false);
                } else {
                    self.save(api, false);
                }
                return true;
            }
        }
        false
    }

    pub(super) fn ui(&mut self, ui: &mut Ui, api: &mut Api, pic: &mut Pictures) {
        if let Some((i, j)) = self.preview
            && let Some(post) = self.posts.get(i)
        {
            let files = arr(&post["main"]);
            if let Some(file) = files.get(j) {
                let nav = viewer(
                    ui,
                    api,
                    pic,
                    post,
                    file,
                    j,
                    files.len(),
                    false,
                    &mut self.zoom,
                );
                if nav == Nav::Back || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    self.preview = None;
                } else if nav == Nav::Next && j + 1 < files.len() {
                    self.preview = Some((i, j + 1));
                    self.zoom = false;
                } else if nav == Nav::Previous && j > 0 {
                    self.preview = Some((i, j - 1));
                    self.zoom = false;
                }
                return;
            }
        }
        let busy = api.busy(KEY);
        let managed = self.channel["managed"] == true;
        let mut back = false;
        ui.horizontal_wrapped(|ui| {
            back = ui.add_enabled(!busy, Button::new("返回资源库")).clicked();
            ui.heading("预览频道或主帖");
            if busy {
                ui.spinner();
                if matches!(self.op, Some(Op::History | Op::Channel))
                    && self.all
                    && ui.button("暂停读取").clicked()
                {
                    self.all = false;
                }
                if self.adding && ui.button("本批完成后停止").clicked() {
                    self.adding = false;
                }
            } else if !self.pending.is_empty() {
                if primary(ui, "核对收录结果").clicked() {
                    self.send(
                        api,
                        Op::Check,
                        json!({"action":"library","checkImported":self.pending}),
                    );
                }
            } else if managed
                && !self.selected.is_empty()
                && primary(ui, format!("收录所选 {} 帖", self.selected.len())).clicked()
            {
                self.failures.clear();
                self.adding = true;
                self.batch(api, true);
            }
        });
        if back {
            if managed && (!self.id.is_empty() || !self.selected.is_empty()) {
                self.save(api, false);
            } else {
                self.close(api);
            }
            return;
        }
        // Users can browse and select already read posts while the next
        // history page is in flight. Lock selection during an actual import.
        if api.busy(KEY) && !matches!(self.op, Some(Op::History)) {
            ui.disable();
        }
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        }
        if self.channel.is_null() {
            self.source_ui(ui, api);
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.strong(text(&self.channel, "title"));
            ui.weak(format!(
                "已读取 {} 帖  ·  已收录 {} 帖",
                self.posts.len(),
                self.imported.len()
            ));
            if !managed {
                ui.weak("当前账号没有该频道的管理权限。");
            } else if self.done {
                ui.weak("已读完");
            } else if !busy && self.pending.is_empty() {
                if ui.button("读取下一页").clicked() {
                    self.all = false;
                    self.history(api);
                }
                if ui.button("继续读取全部").clicked() {
                    self.all = true;
                    self.history(api);
                }
            }
            if !busy && (!self.id.is_empty() || !self.selected.is_empty()) {
                if self.discard {
                    if ui.button("确认丢弃草稿").clicked() {
                        self.selected.clear();
                        self.save(api, false);
                    }
                    if ui.button("取消").clicked() {
                        self.discard = false;
                    }
                } else if ui.link("丢弃草稿").clicked() {
                    self.discard = true;
                }
            }
        });
        if !managed {
            return;
        }
        if !self.pending.is_empty() && !self.adding {
            ui.weak(format!(
                "有 {} 帖待核对。核对只读取已有记录，不会重新提交。",
                self.pending.len()
            ));
            ui.disable();
        }
        if !self.failures.is_empty() {
            ui.collapsing(
                format!("{} 帖未收录，已保留勾选", self.failures.len()),
                |ui| {
                    for f in &self.failures {
                        ui.label(text(f, "reason"));
                    }
                },
            );
        }
        let count = self.posts.len().saturating_sub(self.imported.len());
        let mut all = count > 0 && self.selected.len() == count;
        if ui
            .checkbox(
                &mut all,
                format!(
                    "全选已读取的 {count} 帖  ·  已选 {} 帖",
                    self.selected.len()
                ),
            )
            .changed()
        {
            self.selected.clear();
            if all {
                self.selected.extend(
                    self.posts
                        .iter()
                        .map(|p| text(p, "id"))
                        .filter(|id| !self.imported.contains(*id))
                        .map(str::to_owned),
                );
            }
        }
        pager(ui, &mut self.offset, self.posts.len());
        ScrollArea::vertical()
            .id_salt(("collect", self.offset))
            .show(ui, |ui| {
                for (i, post) in self.posts.iter().enumerate().skip(self.offset).take(PAGE) {
                    let id = text(post, "id");
                    ui.horizontal(|ui| {
                        let mut selected = self.selected.contains(id);
                        if self.imported.contains(id) {
                            ui.weak("已收录");
                        } else if ui.checkbox(&mut selected, "").changed() {
                            if selected {
                                self.selected.insert(id.into());
                            } else {
                                self.selected.remove(id);
                            }
                        }
                        if ui
                            .link(if self.expanded == Some(i) {
                                "收起"
                            } else {
                                "预览"
                            })
                            .clicked()
                        {
                            self.expanded = (self.expanded != Some(i)).then_some(i);
                        }
                        ui.weak(when(post));
                        ui.weak(format!("{} 项", arr(&post["main"]).len()));
                        ui.add(Label::new(text(post, "title")).truncate());
                    });
                    if self.expanded == Some(i) {
                        telegram(ui, api, post, None, "在 Telegram 查看原帖");
                        ui.label(text(post, "text"));
                        for (j, file) in arr(&post["main"]).iter().enumerate() {
                            ui.horizontal(|ui| {
                                if pic.draw(ui, api, file, vec2(200., 135.), false).clicked() {
                                    self.preview = Some((i, j));
                                    self.zoom = false;
                                }
                                telegram(ui, api, post, Some(file), "Telegram");
                                ui.add(Label::new(text(file, "name")).truncate());
                            });
                        }
                    }
                    ui.separator();
                }
            });
    }

    fn source_ui(&mut self, ui: &mut Ui, api: &mut Api) {
        ui.weak("选择你管理的频道或粘贴主帖链接。仅收录勾选的主帖，不会自动下载。");
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.source)
                    .hint_text("频道链接、主帖链接、@用户名或频道 ID")
                    .char_limit(2048)
                    .desired_width((ui.available_width() - 130.).max(100.)),
            );
            if ui.button("选择频道").clicked() {
                self.send(api, Op::Channels, json!({"action":"channels"}));
            }
        });
        ui.add_enabled_ui(!self.source.trim().is_empty(), |ui| {
            ui.horizontal_wrapped(|ui| {
                let target = links::parse(&self.source);
                if primary(ui, "预览整个频道").clicked() {
                    self.all = true;
                    self.send(
                        api,
                        Op::Channel,
                        json!({"action":"resolve","libraryPreview":true,"source":target.channel}),
                    );
                }
                if let Some(link) = target.post
                    && ui.button("只看这条主帖").clicked()
                {
                    self.source = link;
                    self.send(
                        api,
                        Op::Single,
                        json!({"action":"post","source":self.source}),
                    );
                }
            });
        });
        let mut resume = None;
        ScrollArea::vertical().show(ui, |ui| {
            if !self.channels.is_null() {
                let query = self.source.trim().trim_start_matches('@').to_lowercase();
                ui.strong("可管理的频道");
                for c in arr(&self.channels["items"])
                    .iter()
                    .filter(|c| c["managed"] == true)
                {
                    if (query.is_empty()
                        || query.contains('/')
                        || ["title", "id", "username"]
                            .iter()
                            .any(|k| text(c, k).to_lowercase().contains(&query)))
                        && ui
                            .link(format!("{}  ·  {}", text(c, "title"), text(c, "id")))
                            .clicked()
                    {
                        self.source = text(c, "id").to_owned();
                    }
                }
                if self.channels["partial"] == true {
                    ui.weak("只读到部分频道，也可直接粘贴链接。");
                }
            }
            let drafts = arr(&self.drafts["items"]);
            if !drafts.is_empty() {
                ui.heading("收录草稿");
            }
            for draft in drafts {
                ui.horizontal(|ui| {
                    if ui.button("继续选帖").clicked() {
                        resume = Some(draft["id"].clone());
                    }
                    ui.label(text(draft, "title"));
                    ui.weak(format!("已选 {} 帖", n(&draft["progress"], "selected")));
                });
            }
        });
        if let Some(id) = resume {
            self.send(
                api,
                Op::Resume,
                json!({"action":"scans","kind":"import","id":id}),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_import_keeps_unconfirmed_selection_until_reconciliation() {
        let mut c = Collector::default();
        c.restore(json!({"items":[{"kind":"import","id":"demo","snapshot":{
            "read":{"source":"-10012345","channel":{"managed":true},
            "selected":["a","b"],"posts":[{"id":"a"},{"id":"b"}],"done":true},
            "imported":[],"unconfirmed":["a","b"]
        }}]}));
        assert_eq!(c.selected.len(), 2);
        assert_eq!(c.pending, ["a", "b"]);
        c.accept(vec!["a".into()]);
        assert!(c.pending.is_empty());
        assert!(c.imported.contains("a"));
        assert_eq!(c.selected.into_iter().collect::<Vec<_>>(), ["b"]);
    }
}
