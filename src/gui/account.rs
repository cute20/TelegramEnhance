use super::{Api, bytes, directory};
use egui::{self, Button, Color32, RichText, TextEdit, Ui, vec2};
use serde_json::{Value as V, json};

#[derive(Default)]
pub(super) struct Account {
    initialized: bool,
    stage: String,
    id: String,
    hash: String,
    value: String,
    credentials: bool,
    proxy: String,
    host: String,
    port: String,
    username: String,
    password: String,
    clear: bool,
    dir: String,
    dup: String,
    parallel: usize,
    reserve: u64,
    cache: u64,
    confirm: &'static str,
    info: String,
    note: String,
    pending_save: Option<V>,
}

fn txt(v: &V) -> String {
    v.as_str().unwrap_or_default().to_string()
}
fn field(ui: &mut Ui, label: &str, value: &mut String, hint: &str, secret: bool) -> egui::Response {
    ui.label(RichText::new(label).strong());
    let response = ui.add_sized(
        [ui.available_width(), 39.],
        TextEdit::singleline(value)
            .id_salt(label)
            .password(secret)
            .hint_text(hint)
            .margin(egui::Margin::symmetric(10, 8)),
    );
    if secret && let Some(mut state) = TextEdit::load_state(ui.ctx(), response.id) {
        state.clear_undoer();
        TextEdit::store_state(ui.ctx(), response.id, state);
    }
    response
}
fn primary(ui: &mut Ui, label: &str) -> bool {
    ui.add(
        Button::new(RichText::new(label).strong().color(Color32::WHITE))
            .fill(Color32::from_rgb(37, 96, 218))
            .corner_radius(8.)
            .min_size(vec2(104., 37.)),
    )
    .clicked()
}
fn challenge(stage: &str) -> Option<(&'static str, &'static str, &'static str)> {
    match stage {
        "WAIT_PHONE" => Some(("phone", "手机号码", "输入含国际区号的手机号")),
        "WAIT_CODE" => Some(("code", "Telegram 验证码", "输入收到的验证码")),
        "WAIT_PASSWORD" => Some(("password", "两步验证密码", "输入 Telegram 两步验证密码")),
        "WAIT_EMAIL" => Some(("email", "验证邮箱", "输入邮箱地址")),
        "WAIT_EMAIL_CODE" => Some(("emailCode", "邮箱验证码", "输入收到的邮箱验证码")),
        _ => None,
    }
}

impl Account {
    fn init(&mut self, api: &Api) {
        let v = &api.status;
        if !self.initialized {
            self.initialized = true;
            self.id = v["apiId"]
                .as_i64()
                .map(|x| x.to_string())
                .unwrap_or_default();
            self.credentials = v["hasApiHash"] != true;
            let p = &v["proxy"];
            self.proxy = txt(&p["type"]);
            self.host = txt(&p["host"]);
            self.port = p["port"]
                .as_u64()
                .filter(|&n| n > 0)
                .map(|n| n.to_string())
                .unwrap_or_default();
            self.username = txt(&p["username"]);
            let prefs = &v["prefs"];
            self.dir = txt(&prefs["dir"]);
            self.dup = txt(&prefs["dup"]);
            self.parallel = prefs["parallel"].as_u64().unwrap_or(3) as usize;
            self.reserve = prefs["reserveMb"].as_u64().unwrap_or(1024);
            self.cache = prefs["cacheMb"].as_u64().unwrap_or(512);
        }
        if self.stage != txt(&v["stage"]) {
            self.stage = txt(&v["stage"]);
            self.value.clear();
            self.note.clear();
            self.confirm = "";
        }
    }
    fn proxy_value(&self) -> Result<V, &'static str> {
        if !matches!(self.proxy.as_str(), "SOCKS5" | "HTTP") {
            return Ok(json!({"type":self.proxy}));
        }
        let port = self.port.trim().parse::<u16>().ok().filter(|n| *n != 0);
        if self.host.trim().is_empty() || port.is_none() {
            return Err("请填写有效的代理地址与端口。");
        }
        Ok(
            json!({"type":self.proxy,"host":self.host.trim(),"port":port,"username":self.username,"password":self.password,"clearPassword":self.clear}),
        )
    }
    pub(super) fn auth_reply(&mut self, api: &mut Api) {
        for action in [
            "connect",
            "testProxy",
            "config",
            "auth",
            "disconnect",
            "resend",
            "logout",
        ] {
            let Some(result) = api.take(&format!("auth.{action}")) else {
                continue;
            };
            match result {
                Err(e) => self.note = e,
                Ok(v) => match action {
                    "config" => {
                        self.hash.clear();
                        self.password.clear();
                        self.clear = false;
                        if self.stage == "DISCONNECTED" {
                            api.send("auth.connect", json!({"action":"connect"}));
                        } else {
                            self.note = "已更新连接设置。".into();
                        }
                    }
                    "testProxy" => {
                        self.note = format!(
                            "{}  {}",
                            txt(&v["message"]),
                            v["milliseconds"]
                                .as_u64()
                                .map(|n| format!("{n} ms"))
                                .unwrap_or_default()
                        )
                    }
                    _ => {
                        self.value.clear();
                        self.note.clear();
                    }
                },
            }
        }
    }
    fn network(&mut self, ui: &mut Ui, api: &mut Api, logged: bool) {
        ui.strong("联网方式");
        ui.horizontal_wrapped(|ui| {
            for (key, label) in [
                ("DIRECT", "直连"),
                ("SYSTEM", "系统代理"),
                ("SOCKS5", "SOCKS5"),
                ("HTTP", "HTTP"),
            ] {
                if ui
                    .selectable_value(&mut self.proxy, key.into(), label)
                    .changed()
                {
                    self.password.clear();
                    self.clear = false;
                    self.note.clear();
                }
            }
        });
        if matches!(self.proxy.as_str(), "SOCKS5" | "HTTP") {
            let mut changed = false;
            ui.columns(2, |cols| {
                changed |=
                    field(&mut cols[0], "代理地址", &mut self.host, "127.0.0.1", false).changed();
                changed |= field(&mut cols[1], "端口", &mut self.port, "端口号", false).changed();
            });
            changed |= field(ui, "用户名（可选）", &mut self.username, "用户名", false).changed();
            if changed {
                self.password.clear();
                self.clear = false;
                self.note.clear();
            }
            let old = &api.status["proxy"];
            let same = old["hasPassword"] == true
                && old["host"] == self.host.trim()
                && old["port"].as_u64() == self.port.parse().ok()
                && old["username"] == self.username
                && old["type"] == self.proxy;
            field(
                ui,
                "代理密码（可选）",
                &mut self.password,
                if same {
                    "留空沿用已保存的密码"
                } else {
                    "代理密码"
                },
                true,
            );
            if same && self.password.is_empty() {
                ui.checkbox(&mut self.clear, "清除已保存的代理密码");
            } else {
                self.clear = false;
            }
        }
        ui.add_space(8.);
        ui.horizontal_wrapped(|ui| {
            if !logged && ui.button("返回").clicked() {
                self.credentials = true;
            }
            let test = ui.button("测试连接").clicked();
            let save = primary(
                ui,
                if logged {
                    "保存并应用"
                } else {
                    "保存并连接"
                },
            );
            if test || save {
                let proxy = match self.proxy_value() {
                    Ok(p) => p,
                    Err(e) => {
                        self.note = e.into();
                        return;
                    }
                };
                self.note.clear();
                if test {
                    api.send(
                        "auth.testProxy",
                        json!({"action":"testProxy","proxy":proxy}),
                    );
                } else {
                    let mut config = json!({"action":"config","proxy":proxy});
                    if !logged {
                        config["apiId"] = json!(self.id.trim().parse::<i32>().unwrap_or_default());
                        config["apiHash"] = json!(self.hash.trim());
                    }
                    api.send("auth.config", config);
                }
            }
        });
    }
    pub(super) fn connection(&mut self, ui: &mut Ui, api: &mut Api) {
        self.init(api);
        self.auth_reply(api);
        let logged = api.status["authorized"] == true;
        if !logged {
            ui.heading("连接 Telegram");
            ui.add_space(5.);
            let step = if self.stage != "DISCONNECTED" {
                2
            } else if self.credentials {
                0
            } else {
                1
            };
            ui.columns(3, |cols| {
                for (i, name) in ["应用凭据", "联网方式", "账号验证"].iter().enumerate()
                {
                    let ui = &mut cols[i];
                    let color = if i <= step {
                        ui.visuals().hyperlink_color
                    } else {
                        ui.visuals().weak_text_color()
                    };
                    ui.colored_label(color, format!("{}   {name}", i + 1));
                    ui.add(
                        egui::ProgressBar::new(if i <= step { 1. } else { 0. })
                            .fill(color)
                            .desired_height(3.),
                    );
                }
            });
            ui.add_space(12.);
        }
        let busy = api.pending.keys().any(|s| s.starts_with("auth."));
        ui.add_enabled_ui(!busy, |ui| {
            if logged || (self.stage == "DISCONNECTED" && !self.credentials) {
                self.network(ui, api, logged);
            } else if self.stage == "DISCONNECTED" {
                field(ui, "API ID", &mut self.id, "填写数字 ID", false);
                let has = api.status["hasApiHash"] == true;
                field(
                    ui,
                    "API Hash",
                    &mut self.hash,
                    if has {
                        "留空沿用原凭据"
                    } else {
                        "填写 32 位 API Hash"
                    },
                    true,
                );
                ui.add_space(4.);
                ui.horizontal_wrapped(|ui| {
                    if ui.link("前往 Telegram 开发者页面").clicked() {
                        api.open("https://my.telegram.org/");
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if primary(ui, "下一步") {
                            let hash = self.hash.trim();
                            if !self.id.trim().parse::<i32>().is_ok_and(|n| n > 0)
                                || (!(has && hash.is_empty())
                                    && (hash.len() != 32
                                        || !hash.bytes().all(|c| c.is_ascii_hexdigit())))
                            {
                                self.note = "请填写有效的 API ID 和 API Hash。".into();
                            } else {
                                self.note.clear();
                                self.credentials = false;
                            }
                        }
                    });
                });
            } else if let Some((kind, title, hint)) = challenge(&self.stage) {
                let response = field(
                    ui,
                    title,
                    &mut self.value,
                    hint,
                    !matches!(kind, "phone" | "email"),
                );
                if let Some(h) = api.status["hint"].as_str().filter(|x| !x.is_empty()) {
                    ui.weak(h);
                }
                ui.horizontal_wrapped(|ui| {
                    if primary(ui, "继续")
                        || (response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                    {
                        if self.value.trim().is_empty() {
                            self.note = "请先填写验证信息。".into();
                        } else {
                            api.send(
                                "auth.auth",
                                json!({"action":"auth","kind":kind,"value":self.value}),
                            );
                        }
                    }
                    if api.status["canResend"] == true && ui.button("重新发送").clicked() {
                        api.send("auth.resend", json!({"action":"resend"}));
                    }
                    if let Some(n) = api.status["resendIn"].as_u64().filter(|n| *n > 0) {
                        ui.weak(format!("{n} 秒后可重新发送"));
                    }
                });
            } else {
                ui.label(match self.stage.as_str() {
                    "WAIT_OTHER_DEVICE" => "请在已登录的 Telegram 设备上确认登录。",
                    "WAIT_REGISTRATION" => "请使用已注册的 Telegram 账号。",
                    "ERROR" => "连接遇到问题，请断开后重新配置。",
                    "CLOSING" => "正在断开连接…",
                    _ => "正在连接 Telegram…",
                });
            }
            if self.stage != "DISCONNECTED" {
                ui.horizontal(|ui| {
                    if ui.button("断开连接").clicked() {
                        if logged {
                            self.confirm = "disconnect";
                        } else {
                            api.send("auth.disconnect", json!({"action":"disconnect"}));
                        }
                    }
                    if logged && ui.button("注销本机登录").clicked() {
                        self.confirm = "logout";
                    }
                });
            }
        });
        if busy {
            ui.spinner();
        }
        if !self.note.is_empty() {
            ui.label(&self.note);
        }
        if let Some(err) = api.status["error"].as_str().filter(|e| !e.is_empty()) {
            ui.colored_label(ui.visuals().error_fg_color, err);
        }
    }

    pub(super) fn settings(&mut self, ui: &mut Ui, api: &mut Api) {
        self.init(api);
        for op in ["dir", "save", "clear", "inspect", "info"] {
            let Some(result) = api.take(&format!("settings.{op}")) else {
                continue;
            };
            match result {
                Ok(v) => match op {
                    "dir" => {
                        self.info =
                            format!("可用空间 {}", bytes(v["freeBytes"].as_u64().unwrap_or(0)));
                        if let Some(pending) = &self.pending_save {
                            if v["nonEmpty"] == true && api.status["prefs"]["dir"] != pending["dir"]
                            {
                                self.confirm = "save";
                            } else {
                                self.save(api);
                            }
                        }
                    }
                    "save" => {
                        self.info = "下载偏好已保存".into();
                        api.send("desk.status", json!({"action":"status"}));
                    }
                    "clear" => {
                        self.info = format!("已清理 {}", bytes(v["removed"].as_u64().unwrap_or(0)))
                    }
                    "inspect" => {
                        self.info = format!(
                            "检查通过，{} 条记录，{} 个文件条目",
                            v["records"], v["files"]
                        )
                    }
                    _ => {
                        self.info = format!(
                            "数据目录  {}\n缩略图占用  {}",
                            txt(&v["root"]),
                            bytes(v["cacheBytes"].as_u64().unwrap_or(0))
                        )
                    }
                },
                Err(e) => {
                    self.pending_save = None;
                    self.info = e;
                }
            }
        }
        ui.heading("设置");
        egui::ScrollArea::vertical().auto_shrink([false,false]).show(ui,|ui|{
            ui.set_max_width(780.);
            egui::Frame::group(ui.style()).fill(ui.visuals().window_fill).inner_margin(18).show(ui,|ui|{
                ui.set_width(ui.available_width());
                if api.busy("settings.dir") || api.busy("settings.save") { ui.disable(); }
                ui.strong("默认下载目录");
                directory(ui,&mut self.dir);
                ui.horizontal_wrapped(|ui|{
                    ui.label("重复文件");
                    ui.selectable_value(&mut self.dup,"skip".into(),"跳过已下载的文件");
                    ui.selectable_value(&mut self.dup,"keep".into(),"重复文件另存");
                });
                ui.horizontal_wrapped(|ui|{
                    ui.label("并发文件数");
                    ui.add(egui::DragValue::new(&mut self.parallel).range(1..=4));
                    ui.label("预留空间");
                    ui.add(egui::DragValue::new(&mut self.reserve).range(0..=1048576).suffix(" MB"));
                    ui.label("缩略图磁盘缓存");
                    ui.add(egui::DragValue::new(&mut self.cache).range(64..=4096).suffix(" MB"));
                });
                ui.add_enabled_ui(!api.busy("settings.dir") && !api.busy("settings.save"),|ui|ui.horizontal(|ui|{
                    let check=ui.button("检查位置").clicked();
                    let save=primary(ui,"保存下载偏好");
                    if save || check{
                        self.pending_save=save.then(||json!({"dir":self.dir.trim(),"dup":self.dup,"parallel":self.parallel,"reserveMb":self.reserve,"cacheMb":self.cache}));
                        api.send("settings.dir",json!({"action":"checkDir","dir":self.dir.trim()}));
                    }
                }));
            });
            egui::Frame::group(ui.style()).fill(ui.visuals().window_fill).inner_margin(18).show(ui,|ui|{
                ui.strong(format!("应用信息    v{}",env!("CARGO_PKG_VERSION")));
                ui.horizontal_wrapped(|ui|{
                    if ui.button("检查运行状态").clicked(){api.send("settings.info",json!({"action":"diagnostics"}));}
                    if ui.button("清理缩略图缓存").clicked(){self.confirm="clear";}
                    if ui.add_enabled(!api.busy("settings.inspect"),Button::new("检查记录完整性")).clicked(){api.send("settings.inspect",json!({"action":"inspectRecords"}));}
                });
                if !self.info.is_empty(){ui.label(&self.info);}
            });
            egui::Frame::group(ui.style()).fill(ui.visuals().window_fill).inner_margin(18).show(ui,|ui|{
                ui.set_width(ui.available_width());
                ui.strong("Telegram 连接");
                self.connection(ui,api);
            });
        });
        if !self.confirm.is_empty() {
            egui::Modal::new("settings-confirm".into()).show(ui.ctx(), |ui| {
                ui.set_max_width(380.);
                ui.heading("确认操作");
                ui.label(match self.confirm {
                    "disconnect" => "断开后暂停网络传输，本次运行需手动重新连接。保留登录。",
                    "logout" => "将清除本机登录会话，下次需要重新验证账号。保留已保存的文件。",
                    "clear" => "仅清理预览缓存，保留原文件和任务。",
                    _ => "新目录已有文件。缺少对应记录时可能重复下载，是否使用该目录？",
                });
                ui.horizontal(|ui| {
                    if ui.button("取消").clicked() {
                        self.confirm = "";
                        self.pending_save = None;
                    }
                    if primary(ui, "确认") {
                        match self.confirm {
                            "save" => self.save(api),
                            "clear" => {
                                api.send("settings.clear", json!({"action":"clearCache"}));
                            }
                            "disconnect" | "logout" => {
                                api.send(
                                    &format!("auth.{}", self.confirm),
                                    json!({"action":self.confirm}),
                                );
                            }
                            _ => {}
                        }
                        self.confirm = "";
                    }
                });
            });
        }
    }
    fn save(&mut self, api: &mut Api) {
        if let Some(p) = self.pending_save.take() {
            api.send("settings.save", json!({"action":"savePrefs","prefs":p}));
        }
    }
}
