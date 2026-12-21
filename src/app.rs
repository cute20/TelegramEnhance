use crate::{
    reader::Reader,
    store::{Store, Tx},
    telegram::{Deletions, Telegram},
};
use anyhow::{Result, bail, ensure};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::Notify;

#[async_trait]
pub trait Remote: Send + Sync {
    fn status(&self) -> Value;
    fn session(&self) -> Result<(String, u64)>;
    fn take_deletions(&self, _expected: &Session) -> Deletions {
        Deletions::new()
    }
    async fn auth(&self, input: Value) -> Result<Value>;
    async fn read(&self, g: u64, req: Value) -> Result<Value>;
    async fn chunk(&self, g: u64, f: i32, offset: i64, count: i32) -> Result<Vec<u8>>;
    async fn finish(&self, g: u64, f: i32, size: i64) -> Result<()>;
    async fn cancel(&self, g: u64, f: i32);
}
pub struct Live {
    pub tg: Arc<Telegram>,
    pub reader: Reader,
}
#[async_trait]
impl Remote for Live {
    fn status(&self) -> Value {
        self.tg.status()
    }
    fn session(&self) -> Result<(String, u64)> {
        self.tg.session()
    }
    fn take_deletions(&self, expected: &Session) -> Deletions {
        self.tg.take_deletions(expected)
    }
    async fn auth(&self, input: Value) -> Result<Value> {
        self.tg.command(input).await
    }
    async fn read(&self, g: u64, req: Value) -> Result<Value> {
        self.reader.call(g, req).await
    }
    async fn chunk(&self, g: u64, f: i32, offset: i64, count: i32) -> Result<Vec<u8>> {
        self.tg.chunk(g, f, offset, count).await
    }
    async fn finish(&self, g: u64, f: i32, size: i64) -> Result<()> {
        self.tg.finish(g, f, size).await
    }
    async fn cancel(&self, g: u64, f: i32) {
        self.tg.cancel(g, f).await
    }
}

pub type Session = (String, u64);
pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
pub fn uid() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("").trim()
}
pub fn required<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    let s = text(v, k);
    ensure!(!s.is_empty(), "缺少参数 {k}");
    Ok(s)
}
pub fn digest(data: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(data.as_ref()))
}
pub fn page(v: &Value) -> (usize, usize) {
    (
        v["offset"].as_u64().unwrap_or(0) as usize,
        v["limit"].as_u64().unwrap_or(40).clamp(1, 500) as usize,
    )
}
pub fn list(v: &Value) -> Result<&Vec<Value>> {
    v["items"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("来源返回的清单不完整"))
}
pub fn matches(s: &str, q: &str) -> bool {
    let s = s.to_lowercase();
    q.to_lowercase()
        .split_whitespace()
        .all(|word| s.contains(word))
}
pub fn next_cursor(v: &Value, old: &str) -> Result<String> {
    let next = text(v, "cursor");
    if v["done"] == true {
        return Ok(String::new());
    }
    ensure!(
        !next.is_empty() && next != old,
        "尚未确认读取边界，已保留原位置"
    );
    Ok(next.into())
}
pub fn folder(dir: &str) -> Result<PathBuf> {
    let p = Path::new(dir);
    ensure!(
        p.is_absolute()
            && !dir.contains('\0')
            && !dir.starts_with(r"\\.\")
            && !dir.starts_with(r"\\?\")
            && !p
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir)),
        "请输入完整、有效的本地目录"
    );
    ensure!(!p.is_file(), "保存位置必须是目录");
    Ok(p.to_owned())
}
pub fn existing(p: &Path) -> Result<&Path> {
    p.ancestors()
        .find(|q| q.is_dir())
        .ok_or_else(|| anyhow::anyhow!("存储设备不在线或目录不可访问"))
}
pub fn free(p: &Path) -> Result<u64> {
    Ok(fs2::available_space(existing(p)?)?)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Prefs {
    pub dir: String,
    pub dup: String,
    pub parallel: usize,
    pub reserve_mb: u64,
    pub cache_mb: u64,
}
impl Default for Prefs {
    fn default() -> Self {
        let dir = std::env::home_dir()
            .unwrap_or_default()
            .join("Downloads")
            .join("TelegramEnhance");
        Self {
            dir: dir.display().to_string(),
            dup: "skip".into(),
            parallel: 3,
            reserve_mb: 1024,
            cache_mb: 512,
        }
    }
}
pub struct App {
    pub db: Store,
    pub remote: Arc<dyn Remote>,
    pub root: PathBuf,
    pub stopping: AtomicBool,
    pub wake: Notify,
    pub batch_finished: Notify,
    pub active: Mutex<HashMap<String, crate::engine::Running>>,
    pub publisher: tokio::sync::Mutex<()>,
    delivery: tokio::sync::Mutex<()>,
    checking: Arc<Mutex<Option<(Session, usize)>>>,
    pub reviews: Mutex<std::collections::HashSet<String>>,
    pub(crate) deletions: Mutex<crate::library::PendingDeletions>,
    pub fault: Mutex<Option<String>>,
}
impl App {
    pub fn new(root: PathBuf, remote: Arc<dyn Remote>) -> Result<Arc<Self>> {
        let db = Store::open(&root)?;
        Ok(Arc::new(Self {
            db,
            remote,
            root,
            stopping: AtomicBool::new(false),
            wake: Notify::new(),
            batch_finished: Notify::new(),
            active: Mutex::default(),
            publisher: tokio::sync::Mutex::new(()),
            delivery: tokio::sync::Mutex::new(()),
            checking: Arc::default(),
            reviews: Mutex::default(),
            deletions: Mutex::default(),
            fault: Mutex::default(),
        }))
    }
    pub fn stop(&self) {
        if !self.closed() {
            self.flush_deletions();
        }
        self.stopping.store(true, Ordering::Release);
        self.wake.notify_waiters()
    }
    pub fn closed(&self) -> bool {
        self.stopping.load(Ordering::Acquire)
    }
    pub fn current(&self, s: &Session) -> Result<()> {
        ensure!(
            !self.closed() && self.remote.session().as_ref().ok() == Some(s),
            "账号或连接状态已改变，请刷新后重试"
        );
        Ok(())
    }
    pub fn write<T>(&self, s: &Session, op: impl FnOnce(&mut Tx) -> Result<T>) -> Result<T> {
        self.current(s)?;
        self.db.write(&s.0, |tx| {
            let out = op(tx)?;
            self.current(s)?;
            Ok(out)
        })
    }
    pub async fn read(&self, s: &Session, v: Value) -> Result<Value> {
        self.current(s)?;
        let result = self.remote.read(s.1, v).await?;
        self.current(s)?;
        Ok(result)
    }
    pub fn prefs(&self) -> Result<Prefs> {
        self.db
            .read("_", |t| Ok(t.get("config", "prefs")?.unwrap_or_default()))
    }
    pub fn record_fault(&self, err: &anyhow::Error) {
        *self.fault.lock().unwrap() = Some(err.to_string())
    }
    // Keep only the operation reference. A tab or process may close between
    // committing a batch and delivering its response. Never persist the form.
    fn outstanding(&self, s: &Session) -> Result<Option<Value>> {
        self.db.read(&s.0, |tx| tx.get("global", "delivery"))
    }
    async fn tracked_create(&self, s: &Session, input: &Value) -> Result<Value> {
        let _guard = self
            .delivery
            .try_lock()
            .map_err(|_| anyhow::anyhow!("上一项提交还在处理，请稍后核对。"))?;
        let op = crate::tasks::operation(input)?;
        let action = required(input, "action")?;
        let marker = json!({"operationId":op,"action":action});
        self.write(s, |tx| {
            if let Some(other) = tx.get::<Value>("global", "delivery")? {
                ensure!(other == marker, "上一次提交尚未核对，请先查看创建结果。");
            }
            tx.put("global", "delivery", &marker)
        })?;
        let result = if action == "saveRule" {
            self.rule_api(s, input).await
        } else {
            self.task_api(s, input).await
        };
        match result {
            Ok(mut item) => {
                item["deliveryId"] = json!(op);
                Ok(item)
            }
            Err(e) => {
                // If a write committed but rendering its response failed, retain
                // the marker for reconciliation on the next status refresh.
                self.write(s, |tx| {
                    let kind = if action == "saveRule" {
                        "ruleOp"
                    } else {
                        "created"
                    };
                    if tx.get::<String>(kind, op)?.is_none() {
                        tx.del("global", "delivery")?;
                    }
                    Ok(())
                })?;
                Err(e)
            }
        }
    }
    fn acknowledge(&self, s: &Session, input: &Value) -> Result<Value> {
        let _guard = self
            .delivery
            .try_lock()
            .map_err(|_| anyhow::anyhow!("正在处理，请稍后再查。"))?;
        let op = crate::tasks::operation(input)?;
        self.write(s, |tx| {
            let Some(marker) = tx.get::<Value>("global", "delivery")? else {
                return Ok(json!({}));
            };
            ensure!(marker["operationId"] == op, "待核对的操作已变更，请刷新。");
            let rule = marker["action"] == "saveRule";
            let kind = if rule { "ruleOp" } else { "created" };
            let mut id = tx.get::<String>(kind, op)?;
            if let Some(key) = &id
                && tx
                    .get::<Value>(if rule { "rule" } else { "task" }, key)?
                    .is_none()
            {
                id = None;
            }
            tx.del("global", "delivery")?;
            Ok(json!({"id":id,"rule":rule}))
        })
    }
    pub async fn call(&self, input: Value) -> Result<Value> {
        let a = required(&input, "action")?;
        match a {
            "status" => {
                let mut v = self.remote.status();
                v["version"] = json!(env!("CARGO_PKG_VERSION"));
                v["prefs"] = json!(self.prefs()?);
                v["summary"] = match self.remote.session() {
                    Ok(s) => {
                        if self.delivery.try_lock().is_ok() {
                            v["pendingWrite"] = json!(self.outstanding(&s)?);
                        }
                        self.summary(&s)?
                    }
                    _ => json!({"active":0,"attention":0}),
                };
                v["backgroundError"] = json!(*self.fault.lock().unwrap());
                return Ok(v);
            }
            "config" | "auth" | "connect" | "resend" | "testProxy" | "logout" | "disconnect" => {
                if matches!(a, "logout" | "disconnect") {
                    self.flush_deletions();
                }
                return self.remote.auth(input).await;
            }
            "diagnostics" => {
                return Ok(
                    json!({"version":env!("CARGO_PKG_VERSION"),"root":self.root,"nativeLoaded":self.remote.status()["nativeLoaded"],"cacheBytes":self.cache_size(None)?,"freeBytes":free(&self.root)?}),
                );
            }
            "quit" => {
                self.stop();
                return Ok(json!({"ok":true}));
            }
            _ => {}
        }
        let s = self.remote.session()?;
        ensure!(
            text(&input, "accountId") == s.0 && input["generation"].as_u64() == Some(s.1),
            "会话已改变，请重新打开此页面"
        );
        let notify = matches!(
            a,
            "savePrefs"
                | "saveRule"
                | "ruleAction"
                | "create"
                | "taskAction"
                | "pauseAll"
                | "restoreAll"
        );
        let result = match a {
            "inspectionProgress" => json!({"records":self.checking.lock().unwrap().as_ref()
                .filter(|(owner,_)| *owner==s).map(|(_,n)| *n)}),
            "inspectRecords" => {
                let db = self.db.clone();
                let progress = self.checking.clone();
                let owner = s.clone();
                tokio::task::spawn_blocking(move || {
                    {
                        let mut active = progress.lock().unwrap();
                        ensure!(active.is_none(), "已有检查正在进行，请稍后再试。");
                        *active = Some((owner.clone(), 0));
                    }
                    let result = db.read(&owner.0, |tx| {
                        tx.inspect(|n| {
                            *progress.lock().unwrap() = Some((owner.clone(), n));
                        })
                    });
                    *progress.lock().unwrap() = None;
                    result
                })
                .await??
            }
            "acknowledge" => self.acknowledge(&s, &input)?,
            "create" | "saveRule" if input["trackResult"] == true => {
                self.tracked_create(&s, &input).await?
            }
            "lookup" if input["trackResult"] == true => {
                let mut item = self.task_api(&s, &input).await?;
                if let Some(marker) = self.outstanding(&s)?
                    && marker["operationId"] == input["operationId"]
                {
                    item["deliveryId"] = marker["operationId"].clone();
                }
                item
            }
            "savePrefs" => {
                let p: Prefs = serde_json::from_value(input["prefs"].clone())?;
                folder(&p.dir)?;
                ensure!(
                    matches!(p.dup.as_str(), "skip" | "keep")
                        && (1..=4).contains(&p.parallel)
                        && p.reserve_mb <= 1048576
                        && (64..=4096).contains(&p.cache_mb),
                    "下载偏好值超出范围"
                );
                self.db.write("_", |t| {
                    self.current(&s)?;
                    t.put("config", "prefs", &p)
                })?;
                self.cache_size(Some(p.cache_mb * 1048576))?;
                json!({"ok":true})
            }
            "checkDir" => self.check_dir(&s, &input).await?,
            "taskAction" if text(&input, "op") == "relocate" => self.relocate(&s, &input).await?,
            "clearCache" => {
                let before = self.cache_size(None)?;
                self.cache_size(Some(0))?;
                json!({"removed":before.saturating_sub(self.cache_size(None)?)})
            }
            "thumbnail" => self.thumbnail(&s, &input).await?,
            "bot" if text(&input, "step") == "recover" => bail!("请从原任务确认恢复"),
            "channels" | "resolve" | "history" | "post" | "comments" | "bot" => {
                self.read(&s, input).await?
            }
            "rules" | "saveRule" | "ruleAction" | "reviews" => self.rule_api(&s, &input).await?,
            "create" | "lookup" | "tasks" | "task" | "taskAction" | "pauseScope" | "pauseAll"
            | "restoreAll" => self.task_api(&s, &input).await?,
            "library" | "import" | "libraryPost" | "syncPost" | "forget" | "forgetDeleted"
            | "seen" | "locate" | "verify" | "scans" | "saveScan" | "forgetScan" => {
                self.library_api(&s, &input).await?
            }
            _ => bail!("未知操作"),
        };
        self.current(&s)?;
        if notify {
            self.wake.notify_waiters();
        }
        Ok(result)
    }
}
