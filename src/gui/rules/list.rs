use super::*;

impl Rules {
    pub(super) fn list(&mut self, ui: &mut Ui, api: &mut Api) {
        let wait = self
            .due
            .map(|t| t.saturating_duration_since(Instant::now()))
            .unwrap_or_default();
        if wait.is_zero() && !api.busy("rules.list") && !Self::busy(api) && self.prompt.is_none() {
            let archived = self.tab == 3;
            if api.send("rules.list", json!({"action":"rules","archived":archived})) {
                self.fetching = Some(archived);
                self.due = Some(Instant::now() + POLL);
                ui.ctx().request_repaint_after(POLL);
            }
        } else if !wait.is_zero() {
            ui.ctx().request_repaint_after(wait);
        }
        let all = std::mem::take(&mut self.items);
        let results: Vec<_> = rows(&all["items"])
            .iter()
            .filter(|r| {
                self.query.trim().is_empty()
                    || search_matches(
                        &format!(
                            "{} {} {} {}",
                            text(r, "name"),
                            text(r, "channelTitle"),
                            text(r, "dir"),
                            text(r, "source")
                        ),
                        &self.query,
                    )
            })
            .collect();
        let enabled = results.iter().filter(|r| r["enabled"] == true).count();
        let old = self.tab;
        ui.horizontal_wrapped(|ui| {
            for (index, name) in ["全部", "已启用", "已暂停", "已归档"].iter().enumerate()
            {
                let count = [
                    results.len(),
                    enabled,
                    results.len() - enabled,
                    results.len(),
                ][index];
                let name = if (old == 3) == (index == 3) && !all.is_null() {
                    format!("{name}  {count}")
                } else {
                    name.to_string()
                };
                if ui.selectable_label(self.tab == index, name).clicked() {
                    self.tab = index;
                    self.offset = 0;
                    self.targeting = false;
                    self.selected.clear();
                }
            }
            if ui
                .add(
                    TextEdit::singleline(&mut self.query)
                        .desired_width(210.)
                        .hint_text("搜索订阅、频道或目录"),
                )
                .changed()
            {
                self.selected.clear();
                self.offset = 0;
                self.targeting = false;
            }
        });
        if (old == 3) != (self.tab == 3) {
            self.reload();
            ui.ctx().request_repaint();
            return;
        }
        ui.add_space(10.);
        let filtered: Vec<_> = results
            .into_iter()
            .filter(|v| match self.tab {
                1 => v["enabled"] == true,
                2 => v["enabled"] == false,
                _ => true,
            })
            .collect();
        if filtered.is_empty() {
            ui.add_space(48.);
            ui.vertical_centered(|ui| {
                if all.is_null() {
                    if api.busy("rules.list") {
                        ui.spinner();
                    } else {
                        ui.weak("暂时无法读取订阅");
                    }
                } else if !self.query.is_empty() || matches!(self.tab, 1 | 2) {
                    ui.heading("未找到匹配的订阅");
                    if ui.button("清除筛选").clicked() {
                        self.query.clear();
                        if self.tab != 3 {
                            self.tab = 0;
                        }
                    }
                } else if self.tab == 3 {
                    ui.heading("没有已归档的订阅");
                } else {
                    ui.heading("还没有自动订阅");
                    ui.label("订阅频道或指定主帖，自动保存新增媒体。");
                    ui.weak("默认只跟踪新内容，也可以选择补查历史。");
                }
            });
        } else {
            if let Some(index) = filtered.iter().position(|r| r["id"] == self.selected) {
                self.offset = index / PAGE * PAGE;
            }
            if self.offset >= filtered.len() {
                self.offset = 0;
            }
            let slice = &filtered[self.offset..(self.offset + PAGE).min(filtered.len())];
            if !slice.iter().any(|v| v["id"] == self.selected) {
                self.selected = text(slice[0], "id").into();
            }
            let wide = ui.available_width() >= 770.;
            let width = (ui.available_width() * 0.36).clamp(258., 405.);
            let height = ui.available_height();
            let mut previous = self.offset;
            let (tab, offset) = (self.tab, self.offset);
            let mut selected = self.selected.clone();
            let mut choose = |ui: &mut Ui| {
                ScrollArea::vertical()
                    .id_salt(("rule-list", tab, offset))
                    .max_height(if wide {
                        height
                    } else {
                        (height * 0.38).max(165.)
                    })
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for item in slice {
                            let id = text(item, "id");
                            let Ok(rule) = serde_json::from_value::<Rule>((*item).clone()) else {
                                continue;
                            };
                            let state = text(item, "state");
                            let w = ui.available_width();
                            ui.push_id(id, |ui| {
                                let resp = Frame::group(ui.style())
                                    .corner_radius(10)
                                    .inner_margin(11)
                                    .fill(if selected == id {
                                        ui.visuals().selection.bg_fill.gamma_multiply(0.18)
                                    } else {
                                        ui.visuals().window_fill()
                                    })
                                    .stroke(if selected == id {
                                        egui::Stroke::new(1_f32, ui.visuals().hyperlink_color)
                                    } else {
                                        ui.visuals().widgets.noninteractive.bg_stroke
                                    })
                                    .show(ui, |ui| {
                                        ui.set_width((w - 24.).max(125.));
                                        ui.add(
                                            egui::Label::new(RichText::new(&rule.name).strong())
                                                .truncate(),
                                        );
                                        ui.colored_label(color(ui, state), label(state));
                                        ui.add(
                                            egui::Label::new(RichText::new(media(&rule)).weak())
                                                .truncate(),
                                        );
                                        ui.add(
                                            egui::Label::new(RichText::new(&rule.dir).small())
                                                .truncate(),
                                        );
                                    })
                                    .response;
                                if resp
                                    .interact(egui::Sense::click())
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text(&rule.name)
                                    .clicked()
                                {
                                    selected = id.into();
                                }
                                ui.add_space(4.);
                            });
                        }
                        if let Some(start) = pages(ui, offset, filtered.len(), PAGE) {
                            previous = start;
                        }
                    });
            };
            if wide {
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(width, height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| choose(ui),
                    );
                    self.selected_rule(ui, api, slice);
                });
            } else {
                choose(ui);
                ui.separator();
                self.selected_rule(ui, api, slice);
            }
            self.selected = selected;
            if previous != self.offset {
                self.offset = previous;
                self.selected.clear();
            }
        }
        self.items = all;
    }

    fn selected_rule(&mut self, ui: &mut Ui, api: &mut Api, items: &[&V]) {
        let Some(item) = items.iter().find(|r| r["id"] == self.selected).copied() else {
            return;
        };
        let Ok(r) = serde_json::from_value::<Rule>(item.clone()) else {
            ui.label("无法读取订阅参数");
            return;
        };
        let state = text(item, "state");
        ScrollArea::vertical()
            .id_salt(("subscription", r.id.as_str()))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                Frame::group(ui.style())
                    .inner_margin(14)
                    .corner_radius(12)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.heading(&r.name);
                            ui.colored_label(color(ui, state), label(state));
                        });
                        ui.weak(format!(
                            "{} · {}   {}",
                            if r.kind == "post" {
                                "指定主帖"
                            } else {
                                "频道"
                            },
                            r.channel_title,
                            r.source
                        ));
                        ui.horizontal_wrapped(|ui| {
                            if r.archived {
                                if ui.button("恢复订阅").clicked() {
                                    self.change(api, &r, "restore");
                                }
                            } else {
                                if ui.button("编辑").clicked() {
                                    self.begin_edit(api, Some(r.clone()));
                                }
                                if ui
                                    .button(if r.enabled {
                                        "暂停订阅"
                                    } else {
                                        "启用订阅"
                                    })
                                    .clicked()
                                {
                                    self.change(
                                        api,
                                        &r,
                                        if r.enabled { "pause" } else { "enable" },
                                    );
                                }
                                if !r.enabled && ui.button("归档订阅").clicked() {
                                    self.change(api, &r, "archive");
                                }
                                if r.enabled
                                    && !["rateLimited", "checkPending", "busy"]
                                        .into_iter()
                                        .any(|k| item[k] == true)
                                    && !matches!(state, "scheduled" | "scanning")
                                    && ui.button("立即检查").clicked()
                                {
                                    self.change(api, &r, "check");
                                }
                            }
                        });
                        ui.add_space(10.);
                        ui.columns(3, |cols| {
                            for (col, (title, value)) in cols.iter_mut().zip([
                                ("累计保存", format!("{} 项", n(&item["saved"]))),
                                ("跳过重复", format!("{} 项", n(&item["skipped"]))),
                                ("已保存大小", bytes(n(&item["bytes"]))),
                            ]) {
                                col.weak(title);
                                col.label(RichText::new(value).size(17.).strong());
                            }
                        });
                        if !r.issue.is_empty() {
                            ui.colored_label(ui.visuals().warn_fg_color, &r.issue);
                        }
                        if n(&item["blockedCount"]) + n(&item["review"]) > 0 {
                            ui.horizontal_wrapped(|ui| {
                                ui.weak(format!(
                                    "{} 帖需核对，{} 帖待自动复查",
                                    n(&item["blockedCount"]),
                                    n(&item["review"])
                                ));
                                if ui.link("查看原因").clicked() {
                                    api.send(
                                        "rules.reviews",
                                        json!({"action":"reviews","id":r.id}),
                                    );
                                }
                            });
                        }
                        ui.add_space(8.);
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            ui.strong("订阅内容");
                            if ui.link("浏览匹配帖子").clicked() {
                                self.preview = Some(Preview::new(r.clone()));
                            }
                        });
                        details(ui, &r);
                        ui.add_space(8.);
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            ui.strong("最近动态");
                            if ui.link("查看下载记录").clicked() {
                                api.rule_tasks(&r.id, &r.name);
                            }
                        });
                        if r.check_pending && r.enabled {
                            ui.label("已请求手动检查，等待读取结果…");
                        } else if let Some(report) = item["lastCheck"].as_object() {
                            ui.label(format!(
                                "{}   {}",
                                when(&report["at"]),
                                check_report(&item["lastCheck"])
                            ));
                        }
                        if r.last_at > 0 {
                            ui.weak(format!(
                                "{}   累计检查 {} 条主帖",
                                date(r.last_at),
                                r.checked
                            ));
                        }
                        let t = &item["latest"];
                        if t.is_object() {
                            ui.weak(format!(
                                "{}   {} · {}",
                                when(&t["updated"]),
                                state_name(text(t, "state")),
                                progress(t)
                            ));
                        }
                        ui.weak(if !r.enabled {
                            "已停止检查新内容".into()
                        } else if item["rateLimited"] == true {
                            format!("Telegram 限流，最早 {} 复查", date(r.next_at))
                        } else if item["busy"] == true {
                            "正在检查…".into()
                        } else {
                            format!("下次检查 {}（北京时间）", date(r.next_at))
                        });
                    });
            });
    }
}
