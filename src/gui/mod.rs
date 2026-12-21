//! Direct Rust desktop host. The worker, session and tray have process lifetime.
//! A native window (and its font atlas, textures and renderer) lives only while open.
mod account;
mod download;
mod library;
mod rules;
mod tasks;
#[cfg(test)]
mod tests;
mod tray;
mod view;
mod window;

use crate::{app::App, telegram::Telegram};
use anyhow::Result;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use view::{bytes, date, directory, kinds};
use winit::event_loop::EventLoop;

const TITLE: &str = "Telegram 资源台";
const ACTIVATE: &str = "activate.request";
pub fn activate(root: &Path) -> Result<()> {
    match fs::File::create_new(root.join(ACTIVATE)) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(anyhow::anyhow!("无法唤起资源台，请从系统托盘打开。{e}")),
    }
}

fn icon() -> egui::IconData {
    let img = image::load_from_memory(include_bytes!("../../icons/icon.png"))
        .expect("embedded application icon")
        .resize_exact(64, 64, image::imageops::FilterType::Triangle)
        .into_rgba8();
    egui::IconData {
        rgba: img.into_raw(),
        width: 64,
        height: 64,
    }
}

type Reply = Result<Value, String>;
enum Event {
    Show,
    Quit,
    Redraw(Instant),
    Background,
    Error(String),
    Reply(u64, String, Reply),
}

#[derive(Clone)]
struct Wake(Arc<dyn Fn(Event) + Send + Sync>);
impl Wake {
    fn send(&self, event: Event) {
        (self.0)(event);
    }
}

enum Jump {
    Rule(String),
    Tasks,
    Batches(String, String),
    Resume(String),
    Task(String),
}
struct Api {
    active_scan: String,
    core: Arc<App>,
    status: Value,
    serial: u64,
    pending: HashMap<String, u64>,
    local_writes: HashSet<u64>,
    ready: HashMap<String, Reply>,
    wake: Wake,
    toast: Option<(String, Instant)>,
    jump: Option<Jump>,
}

impl Api {
    fn busy(&self, key: &str) -> bool {
        self.pending.contains_key(key) || self.ready.contains_key(key)
    }
    fn send(&mut self, key: &str, mut input: Value) -> bool {
        if self.busy(key) {
            return false;
        }
        if let Some(obj) = input.as_object_mut()
            && self.status["generation"].is_number()
        {
            // The login flow has a generation even before an account is authorized.
            obj.insert("accountId".into(), self.status["accountId"].clone());
            obj.insert("generation".into(), self.status["generation"].clone());
        }
        self.serial += 1;
        let token = self.serial;
        if matches!(
            input["action"].as_str(),
            Some("saveScan" | "forgetScan" | "savePrefs" | "acknowledge")
        ) {
            self.local_writes.insert(token);
        }
        self.pending.insert(key.into(), token);
        let key = key.to_owned();
        let wake = self.wake.clone();
        let core = self.core.clone();
        tokio::spawn(async move {
            let result = core.call(input).await.map_err(|e| e.to_string());
            wake.send(Event::Reply(token, key, result));
        });
        true
    }
    fn take(&mut self, key: &str) -> Option<Reply> {
        self.ready.remove(key)
    }
    fn notify(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now() + Duration::from_secs(5)))
    }
    fn open(&mut self, url: &str) {
        let wake = self.wake.clone();
        let url = url.to_owned();
        tokio::spawn(async move {
            if let Err(e) = crate::links::open_telegram(url).await {
                wake.send(Event::Error(e))
            }
        });
    }
    fn show_tasks(&mut self) {
        self.jump = Some(Jump::Tasks)
    }
    fn show_rule(&mut self, id: &str) {
        self.jump = Some(Jump::Rule(id.into()))
    }
    fn rule_tasks(&mut self, id: &str, name: &str) {
        self.jump = Some(Jump::Batches(id.into(), name.into()))
    }
    fn resume_scan(&mut self, id: &str) {
        self.jump = Some(Jump::Resume(id.into()))
    }
}

#[derive(Default, Copy, Clone, PartialEq)]
enum Page {
    #[default]
    Library,
    Tasks,
    Rules,
    Download,
    Settings,
}
#[derive(Default)]
struct Workspace {
    page: Page,
    library: library::Library,
    tasks: tasks::Tasks,
    rules: rules::Rules,
    download: download::Download,
    account: account::Account,
}

struct Desktop {
    api: Api,
    spaces: Workspace,
    tray: bool,
    quit: bool,
    dark: bool,
    compact: bool,
    next_status: Instant,
    verified: bool,
    size: egui::Vec2,
}
impl Desktop {
    fn revalidate(&mut self) {
        self.verified = false;
        self.api.pending.remove("desk.status");
        self.api.send("desk.status", json!({"action":"status"}));
        self.next_status = Instant::now() + Duration::from_secs(1);
    }
    fn event(&mut self, event: Event) {
        match event {
            Event::Show => (),
            Event::Redraw(_) | Event::Background => {}
            Event::Quit => self.quit = tray::confirm_exit(),
            Event::Error(s) => self.api.notify(s),
            Event::Reply(id, key, result) => {
                self.api.local_writes.remove(&id);
                if self.api.pending.get(&key) != Some(&id) {
                    return;
                }
                self.api.pending.remove(&key);
                if key == "desk.status" {
                    match result {
                        Ok(status) => {
                            let old = &self.api.status;
                            if status["accountId"] != old["accountId"]
                                || status["generation"] != old["generation"]
                            {
                                // Stale replies must never reach an identically named control on a new account.
                                self.api.pending.clear();
                                self.api.ready.clear();
                                self.api.toast = None;
                                self.api.jump = None;
                                self.spaces = Workspace::default();
                            }
                            self.api.status = status;
                            self.verified = true;
                        }
                        Err(err) => self.api.notify(err),
                    }
                } else {
                    if matches!(
                        key.as_str(),
                        "auth.logout" | "auth.disconnect" | "auth.connect" | "auth.auth"
                    ) {
                        self.revalidate();
                    } else if key.starts_with("auth.") {
                        self.next_status = Instant::now();
                    }
                    let auth = key.starts_with("auth.");
                    self.api.ready.insert(key, result);
                    if auth {
                        self.spaces.account.auth_reply(&mut self.api);
                    }
                }
            }
        }
    }

    fn background(&mut self) {
        if self.api.status["authorized"] == true {
            self.spaces.download.poll(&mut self.api);
            self.spaces.rules.poll(&mut self.api);
            self.spaces.library.poll(&mut self.api);
        }
    }
    fn update(&mut self, ctx: &egui::Context) {
        if Instant::now() >= self.next_status {
            self.api.send("desk.status", json!({"action":"status"}));
            let secs = if self.api.status["authorized"] == true {
                4
            } else {
                1
            };
            self.next_status = Instant::now() + Duration::from_secs(secs);
        }
        ctx.request_repaint_after(self.next_status.saturating_duration_since(Instant::now()));
        self.api.active_scan = self.spaces.download.active_scan().to_owned();
        self.render(ctx);
    }
}

async fn watch(core: Arc<App>, wake: Wake, notifications: Arc<AtomicBool>) {
    let request = core.root.join(ACTIVATE);
    let mut timer = tokio::time::interval(Duration::from_millis(500));
    let mut notify = false;
    while !core.closed() {
        tokio::select! {
            _=timer.tick()=>{
                if request.exists() && fs::remove_file(&request).is_ok(){wake.send(Event::Show);}
                if std::mem::take(&mut notify) && notifications.load(Ordering::Acquire)
                    && let Ok(s)=core.remote.session() && let Ok(summary)=core.summary(&s)
                    && summary["pending"]==0{
                        tokio::task::spawn_blocking(||{
                            let mut notification=notify_rust::Notification::new();
                            #[cfg(windows)]
                            notification.app_id("io.github.cute20.telegramenhance");
                            let _=notification.appname(TITLE).summary("下载完成").body("当前队列中的下载已完成。").show();
                        });
                    }
            }
            _=core.batch_finished.notified()=>notify=notifications.load(Ordering::Acquire)
        }
    }
}

pub fn run(core: Arc<App>, tg: Arc<Telegram>, custom: bool, hidden: bool) -> Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(3)
        .enable_all()
        .build()?;
    let _entered = rt.enter();
    let event_loop = EventLoop::<Event>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    let wake = Wake(Arc::new(move |e| {
        let _ = proxy.send_event(e);
    }));
    let config = |key: &str| {
        core.db
            .read("_", |tx| tx.get::<bool>("config", key))
            .map(Option::unwrap_or_default)
    };
    let notify = Arc::new(AtomicBool::new(config("notifications")?));
    let mut desktop = Desktop {
        dark: config("nativeDark")?,
        compact: config("compactSidebar")?,
        tray: tray::start(core.clone(), wake.clone(), custom, notify.clone()),
        quit: false,
        spaces: Workspace::default(),
        next_status: Instant::now(),
        verified: false,
        size: egui::vec2(1220., 810.),
        api: Api {
            active_scan: String::new(),
            core: core.clone(),
            status: Value::Null,
            serial: 0,
            pending: HashMap::new(),
            local_writes: HashSet::new(),
            ready: HashMap::new(),
            wake: wake.clone(),
            toast: None,
            jump: None,
        },
    };
    let worker = rt.spawn(core.clone().worker());
    let monitor = rt.spawn(core.clone().monitor());
    let watcher = rt.spawn(watch(core.clone(), wake, notify));
    if tg.status()["hasApiHash"] == true {
        let account = tg.clone();
        rt.spawn(async move {
            let _ = account.command(json!({"action":"connect"})).await;
        });
    }
    let result = window::serve(&mut desktop, event_loop, hidden);
    core.stop();
    watcher.abort();
    rt.block_on(async {
        let _ = tokio::time::timeout(Duration::from_secs(15), async {
            let _ = tokio::join!(worker, monitor);
        })
        .await;
        tg.close().await;
    });
    result
}
