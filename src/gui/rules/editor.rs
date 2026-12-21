use super::*;
use crate::gui::{directory, kinds};
use chrono::NaiveTime;
use uuid::Uuid;

pub(super) struct Editor {
    pub(super) form: Rule,
    original: Rule,
    pub(super) channels: V,
    rescan: bool,
}

fn post_link(source: &str) -> bool {
    let Ok(url) = url::Url::parse(source.trim()) else {
        return false;
    };
    if url.scheme() != "https" || !matches!(url.host_str(), Some("t.me" | "telegram.me")) {
        return false;
    }
    let parts = url.path().trim_matches('/').split('/').collect::<Vec<_>>();
    matches!(parts.as_slice(), ["c", _, _] | [_, _])
        && parts[0] != "joinchat"
        && parts
            .last()
            .is_some_and(|m| m.parse::<u64>().is_ok_and(|n| n > 0))
}
fn normalized(r: &Rule) -> Rule {
    let mut result = r.clone();
    result.source = result.source.trim().into();
    result.name = result.name.trim().into();
    result.dir = result.dir.trim().into();
    result.filter = if result.kind == "post" {
        String::new()
    } else {
        result.filter.trim().into()
    };
    for v in [&mut result.main, &mut result.comments] {
        v.sort();
        v.dedup();
    }
    result
}
fn validate(r: &Rule, save: bool) -> Result<(), String> {
    if r.source.is_empty() {
        return Err("请选择频道或填写来源。".into());
    }
    if r.kind == "post" && !post_link(&r.source) {
        return Err("请粘贴完整的 Telegram 主帖链接。".into());
    }
    if r.main.is_empty() && r.comments.is_empty() {
        return Err("请至少选择一种媒体。".into());
    }
    if save {
        if r.dir.is_empty() {
            return Err("请选择保存目录。".into());
        }
        if !r.start.is_empty() || !r.end.is_empty() {
            for h in [&r.start, &r.end] {
                if h.len() != 5 || NaiveTime::parse_from_str(h, "%H:%M").is_err() {
                    return Err("请用 HH:mm 填写开始和结束时间，或同时留空。".into());
                }
            }
            if r.start == r.end {
                return Err("开始与结束时间不能相同。".into());
            }
        }
    }
    Ok(())
}
impl Editor {
    pub(super) fn new(api: &Api, r: Option<Rule>) -> Self {
        let prefs = &api.status["prefs"];
        let form = r.unwrap_or_else(|| Rule {
            kind: "channel".into(),
            range: "new".into(),
            comments: vec!["video".into()],
            dir: text(prefs, "dir").into(),
            dup: if prefs["dup"] == "keep" {
                "keep"
            } else {
                "skip"
            }
            .into(),
            ..Default::default()
        });
        Self {
            original: normalized(&form),
            form,
            channels: V::Null,
            rescan: false,
        }
    }
    fn source(&mut self, ui: &mut Ui, api: &mut Api) {
        let r = &mut self.form;
        let fixed = !r.id.is_empty();
        ui.horizontal_wrapped(|ui| {
            ui.strong("订阅来源");
            if fixed {
                ui.label(if r.kind == "post" {
                    "指定主帖"
                } else {
                    "频道"
                });
            } else {
                for (key, name) in [("channel", "频道"), ("post", "指定主帖")] {
                    if ui.selectable_label(r.kind == key, name).clicked() && r.kind != key {
                        r.kind = key.into();
                        r.source.clear();
                        r.filter.clear();
                        r.range = "new".into();
                        self.channels = V::Null;
                    }
                }
            }
        });
        if fixed {
            ui.label(format!("{}   {}", r.channel_title, r.source));
            ui.weak("更换来源请新建订阅。");
        } else {
            ui.horizontal(|ui| {
                let channel = r.kind == "channel";
                let width = (ui.available_width() - if channel { 112. } else { 0. }).max(130.);
                if ui
                    .add(
                        TextEdit::singleline(&mut r.source)
                            .char_limit(2048)
                            .desired_width(width)
                            .hint_text(if channel {
                                "频道名、@用户名、ID 或链接"
                            } else {
                                "https://t.me/频道名/消息编号"
                            }),
                    )
                    .changed()
                    && channel
                    && post_link(&r.source)
                {
                    r.kind = "post".into();
                    r.filter.clear();
                    r.range = "new".into();
                    api.notify("已识别主帖链接，范围限定为这一帖。");
                }
                if channel
                    && ui
                        .button(if self.channels.is_null() {
                            "选择频道"
                        } else {
                            "刷新频道"
                        })
                        .clicked()
                {
                    api.send("rules.channels", json!({"action":"channels"}));
                }
            });
            if r.kind == "channel" && self.channels.is_object() {
                let q = r.source.trim().trim_start_matches('@');
                let items = rows(&self.channels["items"])
                    .iter()
                    .filter(|c| {
                        search_matches(
                            &format!(
                                "{} {} {}",
                                text(c, "id"),
                                text(c, "title"),
                                text(c, "username")
                            ),
                            q,
                        )
                    })
                    .take(8)
                    .collect::<Vec<_>>();
                if items.is_empty() {
                    ui.weak("没有找到频道，可直接粘贴频道链接。");
                }
                let mut chosen = None;
                for c in items {
                    if ui
                        .link(format!("{}    {}", text(c, "title"), text(c, "id")))
                        .clicked()
                    {
                        chosen = Some(text(c, "id").to_owned());
                    }
                }
                if self.channels["partial"] == true {
                    ui.weak("列表只包含部分频道。");
                }
                if ui.button("收起频道").clicked() || chosen.is_some() {
                    self.channels = V::Null;
                }
                if let Some(id) = chosen {
                    r.source = id;
                }
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.strong("从哪里开始");
            let options: &[(&str, &str)] = if r.kind == "post" {
                &[("new", "仅跟踪新增评论"), ("all", "含现有内容及新增评论")]
            } else {
                &[
                    ("new", "仅跟踪新帖"),
                    ("month", "最近 30 天及新帖"),
                    ("all", "全部历史及新帖"),
                ]
            };
            for (value, name) in options {
                ui.selectable_value(&mut r.range, value.to_string(), *name);
            }
        });
        let only_replies = r.kind == "post" && r.range == "new";
        if only_replies {
            r.main.clear();
            ui.weak("启用后仅跟踪新评论，跳过已有附件和评论。");
        } else if r.range == "new" {
            ui.weak("从首次成功启用后发布的新帖及其评论开始。");
        } else {
            ui.weak("补查选定范围内的已有内容，并持续跟踪新增评论。");
        }
        ui.separator();
        ui.strong("下载内容");
        if !only_replies {
            kinds(ui, "主帖附件", &mut r.main);
        }
        kinds(ui, "评论区媒体", &mut r.comments);
        ui.weak("可多选，留空表示跳过该部分。");
        if r.kind == "channel" {
            ui.add(
                TextEdit::singleline(&mut r.filter)
                    .desired_width(f32::INFINITY)
                    .hint_text("主帖标签或关键词，例如 #旅行 海边")
                    .char_limit(512),
            );
            ui.weak("标签精确匹配，关键词匹配正文，空格分隔的条件需全部满足。");
        }
    }
}
impl Rules {
    pub(super) fn edit(&mut self, ui: &mut Ui, api: &mut Api) {
        let Some(editor) = self.editor.as_mut() else {
            self.editing = false;
            return;
        };
        Frame::group(ui.style())
            .corner_radius(12)
            .inner_margin(16)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                editor.source(ui, api);
                let r = &mut editor.form;
                ui.separator();
                ui.strong("保存位置");
                let old_dir = r.dir.clone();
                directory(ui, &mut r.dir);
                if old_dir != r.dir {
                    self.dir_info.clear();
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label("重复文件");
                    ui.radio_value(&mut r.dup, "skip".into(), "跳过已下载文件");
                    ui.radio_value(&mut r.dup, "keep".into(), "保留多份，重复文件另存");
                    if ui.button("检查保存位置").clicked() {
                        api.send("rules.dir", json!({"action":"checkDir","dir":r.dir.trim()}));
                    }
                });
                if !self.dir_info.is_empty() {
                    ui.weak(&self.dir_info);
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label("订阅名称");
                    ui.add(
                        TextEdit::singleline(&mut r.name)
                            .char_limit(80)
                            .desired_width(256.)
                            .hint_text("可选，留空自动命名"),
                    );
                    ui.label("执行时段");
                    ui.add(
                        TextEdit::singleline(&mut r.start)
                            .desired_width(64.)
                            .char_limit(5)
                            .hint_text("08:00"),
                    );
                    ui.label("至");
                    ui.add(
                        TextEdit::singleline(&mut r.end)
                            .desired_width(64.)
                            .char_limit(5)
                            .hint_text("22:00"),
                    );
                });
                ui.weak("北京时间，两个时间都留空表示全天。结束时间早于开始时间时跨午夜。");
            });
        let mut r = normalized(&editor.form);
        let edit = !r.id.is_empty();
        let changed = edit && !editor.original.same_filter(&r);
        if changed {
            ui.strong("筛选范围已改变");
            ui.radio_value(
                &mut editor.rescan,
                false,
                "只影响以后，保留可沿用的评论进度",
            );
            if r.range != "new" {
                ui.radio_value(&mut editor.rescan, true, "按新范围重新检查已有内容");
            } else {
                editor.rescan = false;
            }
        } else if edit {
            ui.weak("保留当前启用状态和读取位置。保存目录和去重策略只影响后续批次。");
        }
        let rescan = changed && editor.rescan;
        ui.add_space(8.);
        ui.horizontal_wrapped(|ui|{
            let test=ui.add_enabled(!api.busy("rules.preview"),Button::new("试匹配")).clicked();
            let save=ui.button(RichText::new(if edit{"保存更改"}else{"保存并启用"}).strong()).clicked();
            let pause=!edit && ui.button("保存为暂停").clicked();
            if ui.button("放弃草稿").clicked(){
                self.prompt=Some(Prompt{title:"放弃当前订阅草稿".into(),body:"未提交的更改将丢失。".into(),accept:"放弃更改",request:json!({"action":"discard"})});
            }
            if test||save||pause{
                if let Err(e)=validate(&r,!test){self.error=e;return;}
                self.error.clear();
                if test{
                    if changed{r.since=0;}
                    self.preview=Some(Preview::new(r));
                }else{
                    if !edit{r.enabled=save;}
                    if api.send("rules.dir",json!({"action":"checkDir","dir":r.dir})){
                        self.next=Some(json!({"action":"saveRule","rule":r,"rescan":rescan,"operationId":Uuid::new_v4().to_string(),"trackResult":true}));
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paste_post_does_not_expand_scope() {
        assert!(post_link("https://t.me/c/123456/42"));
        assert!(post_link("https://t.me/news/42?single"));
        for channel in [
            "https://t.me/news",
            "https://t.me/+token",
            "https://t.me/joinchat/123",
            "https://example.com/news/42",
        ] {
            assert!(!post_link(channel));
        }
    }
    #[test]
    fn reorder_and_case_dont_trigger_a_rescan() {
        let mut r = Rule {
            kind: "channel".into(),
            main: vec!["video".into(), "photo".into()],
            filter: "#Test 海".into(),
            ..Default::default()
        };
        let prev = normalized(&r);
        r.main.reverse();
        r.filter = "海  #test".into();
        assert!(normalized(&r).same_filter(&prev));
        r.comments.push("audio".into());
        assert!(!normalized(&r).same_filter(&prev));
    }
    #[test]
    fn preview_allows_missing_folder_but_save_validates_hours() {
        let mut r = Rule {
            source: "@source".into(),
            comments: vec!["photo".into()],
            ..Default::default()
        };
        assert!(validate(&r, false).is_ok());
        assert!(validate(&r, true).is_err());
        r.dir = "d".into();
        r.start = "23:21".into();
        r.end = "02:30".into();
        assert!(validate(&r, true).is_ok());
        r.end = r.start.clone();
        assert!(validate(&r, true).is_err());
    }
}
