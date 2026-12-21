//! Account and generation scoped access to a single Telegram user session.
//! Never accept raw TDLib JSON from the desktop interface.
mod config;
mod desktop;
mod download;
mod native;
mod state;
use anyhow::{Context, Result, bail, ensure};
use config::{Config, Proxy};
pub use config::{protect, unprotect};
use native::{Client, Native};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::time::{sleep, timeout};

pub type Deletions = BTreeMap<String, BTreeSet<String>>;

pub struct TdError {
    pub code: i32,
    // Only for local classification. The raw message may echo request data.
    pub message: String,
}

impl TdError {
    fn new(value: &Value) -> Self {
        Self {
            code: value["code"].as_i64().unwrap_or(-1) as i32,
            message: value["message"].as_str().unwrap_or_default().to_owned(),
        }
    }
    pub fn retry_after(&self) -> Option<u64> {
        let message = self.message.to_ascii_lowercase();
        let flood = message.contains("flood_wait") || message.contains("flood_premium_wait");
        if self.code != 429 && !flood {
            return None;
        }
        // Never echo unrelated numeric details (e.g. phone numbers) from
        // service errors into the UI, log or persisted task issue.
        let delay = ["retry after ", "flood_wait_", "flood_premium_wait_"]
            .iter()
            .find_map(|marker| {
                let (_, suffix) = message.split_once(marker)?;
                suffix
                    .split(|c: char| !c.is_ascii_digit())
                    .next()?
                    .parse::<u64>()
                    .ok()
            })
            .filter(|&n| n <= 31_536_000);
        Some(delay.unwrap_or(60).max(1))
    }
}
impl fmt::Display for TdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(seconds) = self.retry_after() {
            return write!(
                f,
                "Telegram 请求受限，请等待 {seconds} 秒（FLOOD_WAIT_{seconds}）。"
            );
        }
        let msg = &self.message;
        let display = [
            ("PHONE_CODE_INVALID", "验证码不正确，请重新输入。"),
            ("CODE_INVALID", "验证码不正确，请重新输入。"),
            ("PHONE_CODE_EXPIRED", "验证码已过期，请断开后重新连接。"),
            ("PHONE_NUMBER_INVALID", "手机号无效，请检查国家区号和号码。"),
            ("PASSWORD_HASH_INVALID", "两步验证密码不正确。"),
            ("EMAIL_INVALID", "邮箱地址无效。"),
            (
                "API_ID_INVALID",
                "API ID 或 API Hash 无效，请断开后重新设置。",
            ),
            ("FILE_REFERENCE", "文件引用已失效，请重新检查原消息。"),
            (
                "CHANNEL_PRIVATE",
                "无法访问频道，请核对账号是否有读取权限。",
            ),
        ]
        .into_iter()
        .find_map(|(key, label)| msg.contains(key).then_some(label))
        .unwrap_or(match self.code {
            401 => "授权已失效，请重新登录。",
            403 => "没有权限读取该资源。",
            404 => "未找到对应的 Telegram 资源。",
            500..=599 => "Telegram 服务暂时不可用，请稍后重试。",
            _ => "Telegram 未接受请求，请核对输入及当前连接。",
        });
        write!(f, "{display}（{}）", self.code)
    }
}
impl fmt::Debug for TdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl std::error::Error for TdError {}

struct State {
    config: Config,
    client: Option<Arc<Client>>,
    effective: Option<Proxy>,
    warning: Option<String>,
}

pub struct Telegram {
    root: PathBuf,
    native: Option<Arc<Native>>,
    state: Mutex<State>,
    commands: tokio::sync::Mutex<()>,
    downloads: Mutex<HashMap<(u64, i32), Arc<download::Transfer>>>,
}

impl Telegram {
    pub fn new(root: PathBuf, dll: PathBuf) -> Result<Self> {
        let config = Config::load(&root)?;
        let native = Native::load(&dll).ok();
        Ok(Self {
            root,
            native,
            state: Mutex::new(State {
                config,
                client: None,
                effective: None,
                warning: None,
            }),
            commands: Default::default(),
            downloads: Default::default(),
        })
    }

    fn native(&self) -> Result<&Arc<Native>> {
        self.native
            .as_ref()
            .context("无法加载 TDLib，请检查程序目录中的原生库和系统依赖，修复后重启应用。")
    }

    pub fn status(&self) -> Value {
        let has_handler = desktop::has_telegram_handler();
        let state = self.state.lock().unwrap();
        let config = &state.config;
        let generation = state.client.as_ref().map_or(0, |c| c.id as u64);
        let current = state.client.as_ref().map(|c| c.state.lock().unwrap());
        let fallback = state::AuthState::default();
        let auth = current.as_deref().unwrap_or(&fallback);
        let stage = if state.client.is_none() {
            "DISCONNECTED"
        } else if auth.stage == "READY" && !auth.ready() {
            "STARTING"
        } else {
            auth.stage
        };
        let resend = auth.resend_at.map(|time| {
            time.saturating_duration_since(Instant::now())
                .as_secs_f64()
                .ceil() as u64
        });
        let error = self
            .native()
            .err()
            .map(|e| e.to_string())
            .or_else(|| state.warning.clone())
            .or(auth.error.clone());
        json!({
            "platform":std::env::consts::OS,
            "hasTelegramHandler":has_handler,
            "nativeLoaded":self.native.is_some(),"nativeVersion":self.native.as_ref().map_or("",|n|n.version.as_str()),
            "accountId":if auth.ready(){auth.account.clone()}else{None},"generation":generation,
            "authorized":auth.ready(),"online":auth.connection=="READY" && auth.ready(),
            "stage":stage,"displayName":auth.name,"connectionState":auth.connection,
            "apiId":(config.api_id>0).then_some(config.api_id),"hasApiHash":!config.api_hash.is_empty(),
            "proxy":config.proxy.view(),
            "effectiveProxy":state.effective.as_ref().filter(|_|stage!="DISCONNECTED").map(Proxy::label),
            "error":error,"hint":auth.hint,"canResend":resend==Some(0),"resendIn":resend
        })
    }

    fn active(&self) -> Option<Arc<Client>> {
        self.state
            .lock()
            .unwrap()
            .client
            .clone()
            .filter(|c| !c.state.lock().unwrap().closed)
    }

    pub fn session(&self) -> Result<(String, u64)> {
        let c = self.active().context("请先连接 Telegram。")?;
        let status = c.state.lock().unwrap();
        ensure!(status.ready(), "请先完成 Telegram 授权。");
        Ok((
            status.account.clone().context("尚未确认当前账号。")?,
            c.id as u64,
        ))
    }

    pub fn take_deletions(&self, expected: &(String, u64)) -> Deletions {
        let pending = {
            let state = self.state.lock().unwrap();
            let Some(client) = &state.client else {
                return Deletions::new();
            };
            client
                .state
                .lock()
                .unwrap()
                .take_deletions(client.id as u64, expected)
        };
        // Group messages after releasing the receiver's lock.
        let mut chats = Deletions::new();
        for (chat, message) in pending {
            chats
                .entry(chat.to_string())
                .or_default()
                .insert(message.to_string());
        }
        chats
    }

    fn current(&self, generation: u64) -> Result<Arc<Client>> {
        let c = self.active().context("Telegram 会话已断开。")?;
        ensure!(
            c.id as u64 == generation && c.state.lock().unwrap().ready(),
            "Telegram 账号或会话已变化。"
        );
        Ok(c)
    }

    pub async fn query(&self, generation: u64, request: Value) -> Result<Value> {
        let result = self.current(generation)?.call(request).await;
        self.current(generation)?;
        result
    }

    // Serialize changes to the connection. The receiver is independent and can
    // continue to deliver file receipts while a configuration is being tested.
    pub async fn command(&self, input: Value) -> Result<Value> {
        let _guard = self
            .commands
            .try_lock()
            .map_err(|_| anyhow::anyhow!("连接设置正在处理，请稍后再试。"))?;
        // A second tab might still be confirming logout or entering a code
        // for an earlier account. Never apply that command to a new client.
        if input.get("generation").is_some() || input.get("accountId").is_some() {
            let status = self.status();
            ensure!(
                input
                    .get("generation")
                    .is_none_or(|v| *v == status["generation"])
                    && input
                        .get("accountId")
                        .is_none_or(|v| *v == status["accountId"]),
                "Telegram 账号或连接已变化，请刷新后重试。"
            );
        }
        match input["action"].as_str().unwrap_or_default() {
            "config" => self.configure(&input).await?,
            "testProxy" => {
                let mut p = self.state.lock().unwrap().config.proxy.clone();
                if !input["proxy"].is_null() {
                    p = p.updated(&input["proxy"])?;
                }
                return self.test_proxy(&p.resolve()?).await;
            }
            "connect" => self.connect().await?,
            "auth" | "resend" => {
                let c = self.active().context("请先连接 Telegram。")?;
                let cmd = c.state.lock().unwrap().request(&input)?;
                if let Err(err) = c.call(cmd).await {
                    // Re-open resend only after a confirmed failure and an
                    // authoritative update. Timeouts leave the outcome unknown.
                    if input["action"] == "resend"
                        && let Some(td) = err.downcast_ref::<TdError>()
                        && let Ok(auth) = c.call(json!({"@type":"getAuthorizationState"})).await
                    {
                        c.state
                            .lock()
                            .unwrap()
                            .retry_resend(&auth, td.retry_after().unwrap_or(0));
                    }
                    return Err(err);
                }
            }
            "disconnect" | "logout" => {
                let logout = input["action"] == "logout";
                if logout {
                    self.session()?;
                }
                self.disconnect(logout).await?;
            }
            _ => bail!("不支持的连接操作。"),
        }
        Ok(self.status())
    }

    async fn test_proxy(&self, p: &Proxy) -> Result<Value> {
        if p.is_direct() {
            return Ok(
                json!({"level":"INFO","message":"当前配置使用直连，未执行代理握手。请连接 Telegram 验证实际网络。","milliseconds":null}),
            );
        }
        let start = Instant::now();
        // testProxy is a preinitialization request. A temporary client has no
        // database or credentials and never alters the user's active route.
        let c = self.native()?.client();
        c.call(p.test())
            .await
            .context("代理到 Telegram 的握手失败，请检查代理地址、端口和认证。")?;
        let elapsed = start.elapsed().as_millis();
        drop(c);
        Ok(
            json!({"level":"SUCCESS","message":format!("已通过 {} 完成 Telegram 数据中心握手，当前设置未改变。",p.label()),"milliseconds":elapsed}),
        )
    }

    async fn configure(&self, input: &Value) -> Result<()> {
        let (old, before) = {
            let state = self.state.lock().unwrap();
            (state.config.clone(), state.effective.clone())
        };
        let next = old.updated(input)?;
        let after = next.proxy.resolve()?;
        if let Some(client) = self.active() {
            ensure!(
                next.api_id == old.api_id && next.api_hash == old.api_hash,
                "请先断开 Telegram 再更改 API ID 和 API Hash。"
            );
            ensure!(
                client.state.lock().unwrap().initialized,
                "Telegram 正在切换连接，请稍后再试。"
            );
            if before.as_ref() != Some(&after) {
                if !after.is_direct() {
                    self.test_proxy(&after).await?;
                }
                let applied = client
                    .call(after.apply())
                    .await
                    .and_then(|_| next.save(&self.root));
                if applied.is_err() {
                    let restored = if let Some(original) = before {
                        client.call(original.apply()).await.is_ok()
                    } else {
                        false
                    };
                    if !restored {
                        let warning = "代理设置未保存，无法确认回退结果。请断开后重新连接。";
                        let mut s = self.state.lock().unwrap();
                        s.warning = Some(warning.into());
                        s.effective = None;
                        bail!(warning)
                    }
                    bail!("代理切换或保存失败，已恢复之前的代理。");
                }
                let mut state = self.state.lock().unwrap();
                state.config = next;
                state.effective = Some(after);
                state.warning = None;
                return Ok(());
            }
        }
        next.save(&self.root)?;
        self.state.lock().unwrap().config = next;
        Ok(())
    }

    async fn connect(&self) -> Result<()> {
        if self.active().is_some() {
            return Ok(());
        }
        let config = self.state.lock().unwrap().config.clone();
        ensure!(
            config.api_id > 0 && !config.api_hash.is_empty(),
            "请先保存 API ID 和 API Hash。"
        );
        let proxy = config.proxy.resolve()?;
        let directory = self.root.join("telegram");
        std::fs::create_dir_all(directory.join("database"))
            .context("无法建立 Telegram 会话目录。")?;
        std::fs::create_dir_all(directory.join("cache")).context("无法建立 Telegram 缓存目录。")?;
        let c = self.native()?.client();
        self.downloads.lock().unwrap().clear();
        {
            let mut state = self.state.lock().unwrap();
            state.client = Some(c.clone());
            state.warning = None;
            state.effective = None;
        }
        let configure = async {
            Self::initialize(&c, &directory, &config, &proxy).await?;
            c.call(json!({"@type":"setNetworkType","type":{"@type":"networkTypeOther"}}))
                .await?;
            Ok::<(), anyhow::Error>(())
        }
        .await;
        if let Err(e) = configure {
            let _ = self.disconnect(false).await;
            self.state.lock().unwrap().warning = Some(e.to_string());
            return Err(e);
        }
        self.state.lock().unwrap().effective = Some(proxy);
        c.state.lock().unwrap().initialized = true;
        Ok(())
    }

    // Queue the network gate and proxy before opening the session. TDLib
    // defers some requests until parameters arrive, so do not wait yet.
    async fn initialize(
        c: &Arc<Client>,
        directory: &std::path::Path,
        config: &Config,
        proxy: &Proxy,
    ) -> Result<()> {
        let suspended =
            c.begin(json!({"@type":"setNetworkType","type":{"@type":"networkTypeNone"}}))?;
        let proxy_ready = c.begin(proxy.apply())?;
        c.call(json!({
            "@type":"setTdlibParameters","use_test_dc":false,
            "database_directory":directory.join("database"),"files_directory":directory.join("cache"),
            "database_encryption_key":config.key,"use_file_database":true,"use_chat_info_database":true,
            "use_message_database":true,"use_secret_chats":false,"api_id":config.api_id,"api_hash":config.api_hash,
            "system_language_code":"zh-hans","device_model":"Telegram 资源台",
            "system_version":if cfg!(windows) { "Windows" } else { "Linux" },
            "application_version":env!("CARGO_PKG_VERSION"),
        })).await?;
        suspended.wait(Duration::from_secs(10)).await?;
        proxy_ready.wait(Duration::from_secs(10)).await?;
        Ok(())
    }

    async fn disconnect(&self, logout: bool) -> Result<()> {
        if let Some(c) = self.active() {
            let command = if logout { "logOut" } else { "close" };
            let closing = c.state.lock().unwrap().stage == "CLOSING";
            if !closing {
                let result = c.call(json!({"@type":command})).await;
                if !c.state.lock().unwrap().closed {
                    result?;
                }
            }
            let closed = async {
                while !c.state.lock().unwrap().closed {
                    sleep(Duration::from_millis(40)).await;
                }
            };
            timeout(Duration::from_secs(20), closed)
                .await
                .context("Telegram 尚未确认关闭，请稍后重试。")?;
        }
        self.downloads.lock().unwrap().clear();
        let mut state = self.state.lock().unwrap();
        state.effective = None;
        state.warning = None;
        state.client = None;
        Ok(())
    }

    pub async fn close(&self) {
        let _guard = self.commands.lock().await;
        let _ = self.disconnect(false).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_display_sensitive_service_details() {
        let e = TdError::new(&json!({"code":429,"message":"Too Many Requests: retry after 38"}));
        assert_eq!(e.retry_after(), Some(38));
        let e = TdError::new(&json!({"code":420,"message":"FLOOD_PREMIUM_WAIT_100 +12000000000"}));
        assert_eq!(e.retry_after(), Some(100));
        let e = TdError::new(&json!({"code":429,"message":"RATE_LIMIT: +12000000000"}));
        assert_eq!(e.retry_after(), Some(60));
        let e = TdError::new(&json!({"code":400,"message":"PHONE_NUMBER_INVALID +12000000000"}));
        assert!(!format!("{e:?} {e}").contains("12000000000"));
        assert!(e.to_string().contains("手机号"));
    }

    #[tokio::test]
    async fn missing_dll_still_permits_setup_but_never_connects() {
        let root = tempfile::tempdir().unwrap();
        let tg = Telegram::new(root.path().into(), root.path().join("missing.dll")).unwrap();
        assert_eq!(tg.status()["nativeLoaded"], false);
        assert!(tg.status()["hasTelegramHandler"].is_boolean());
        assert_eq!(tg.status()["stage"], "DISCONNECTED");
        assert!(tg.status()["error"].is_string());
        assert!(tg.command(json!({"action":"connect"})).await.is_err());
        assert!(tg.session().is_err());
        assert!(tg.query(0, json!({"@type":"getMe"})).await.is_err());
        assert!(tg.chunk(0, 1, 0, 1).await.is_err());
        assert!(tg.finish(0, 1, 1).await.is_err());
        let info = tg
            .command(json!({"action":"testProxy","proxy":{"type":"DIRECT"}}))
            .await
            .unwrap();
        assert_eq!(info["level"], "INFO");
        assert!(info["milliseconds"].is_null());
        for stale in [
            json!({"action":"disconnect","accountId":"1","generation":0}),
            json!({"action":"disconnect","accountId":null,"generation":2}),
        ] {
            assert!(tg.command(stale).await.is_err());
        }
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn failed_proxy_probe_uses_draft_without_activating_it() -> Result<()> {
        use tokio::{io::AsyncReadExt, net::TcpListener};
        let dll = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("native/tdjson.dll");
        if !dll.exists() && std::env::var_os("REQUIRE_TDLIB").is_none() {
            return Ok(());
        }
        let root = tempfile::tempdir()?;
        let tg = Telegram::new(root.path().into(), dll)?;
        let server = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = server.local_addr()?.port();
        let probe = tg.command(json!({"action":"testProxy","proxy":{
            "type":"SOCKS5","host":"127.0.0.1","port":port
        }}));
        let refuse = async move {
            let (mut stream, _) = server.accept().await?;
            let version = stream.read_u8().await?;
            assert_eq!(version, 5);
            // Close immediately. The test server never forwards any traffic.
            Ok::<(), std::io::Error>(())
        };
        let (result, server) = timeout(Duration::from_secs(12), async {
            tokio::join!(probe, refuse)
        })
        .await?;
        server?;
        assert!(result.is_err());
        assert_eq!(tg.status()["proxy"]["type"], "DIRECT");
        assert_eq!(tg.status()["stage"], "DISCONNECTED");
        assert!(root.path().read_dir()?.next().is_none());
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn offline_initialization_reaches_phone_stage_without_credentials() -> Result<()> {
        let dll = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("native/tdjson.dll");
        if !dll.exists() && std::env::var_os("REQUIRE_TDLIB").is_none() {
            return Ok(());
        }
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?.join("测试 资源台");
        std::fs::create_dir_all(root.join("database"))?;
        std::fs::create_dir_all(root.join("cache"))?;
        let tg = Telegram::new(root.clone(), dll)?;
        let config = Config::default().updated(&json!({"apiId":1,"apiHash":"0".repeat(32)}))?;
        let proxy = config
            .proxy
            .updated(&json!({"type":"SOCKS5","host":"127.0.0.1","port":1}))?;
        for p in [&proxy, &config.proxy] {
            let c = tg.native()?.client();
            tg.state.lock().unwrap().client = Some(c.clone());
            Telegram::initialize(&c, &root, &config, p).await?;
            let auth = c.call(json!({"@type":"getAuthorizationState"})).await?;
            assert_eq!(auth["@type"], "authorizationStateWaitPhoneNumber");
            assert_eq!(tg.status()["stage"], "WAIT_PHONE");
            assert!(tg.session().is_err());
            tg.disconnect(false).await?;
        }
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn native_smoke_get_option_without_login() {
        let dll = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("native/tdjson.dll");
        if !dll.exists() && std::env::var_os("REQUIRE_TDLIB").is_none() {
            eprintln!(
                "native smoke skipped: install tdjson.dll or set REQUIRE_TDLIB=1 to require it"
            );
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let tg = Telegram::new(dir.path().into(), dll).unwrap();
        let native = tg.native().unwrap();
        assert!(native.version.starts_with("1.8."));
        let c = native.client();
        let (version, state) = tokio::join!(
            c.call(json!({"@type":"getOption","name":"version"})),
            c.call(json!({"@type":"getAuthorizationState"}))
        );
        assert_eq!(version.unwrap()["value"], native.version);
        assert_eq!(
            state.unwrap()["@type"],
            "authorizationStateWaitTdlibParameters"
        );
        tg.state.lock().unwrap().client = Some(c.clone());
        tg.command(json!({"action":"disconnect"})).await.unwrap();
        assert!(c.state.lock().unwrap().closed);
        assert_eq!(tg.status()["stage"], "DISCONNECTED");
        assert!(dir.path().read_dir().unwrap().next().is_none());
    }
}
