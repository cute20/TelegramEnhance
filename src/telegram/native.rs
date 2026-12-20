//! Process-wide TDLib receive loop. TDLib permits concurrent sends but exactly one
//! receiver. Each response is matched by both @client_id and a request-local @extra.
use super::{TdError, state::AuthState};
use anyhow::{Context, Result, bail, ensure};
use libloading::Library;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    ffi::{CStr, CString, c_char},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{sync::oneshot, time::timeout};

type Create = unsafe extern "C" fn() -> i32;
type Send = unsafe extern "C" fn(i32, *const c_char);
type Execute = unsafe extern "C" fn(*const c_char) -> *const c_char;
type Receive = unsafe extern "C" fn(f64) -> *const c_char;

pub(super) struct Native {
    _handle: Library,
    path: PathBuf,
    create: Create,
    send: Send,
    receive: Receive,
    pub version: String,
    clients: Mutex<HashMap<i32, Weak<Client>>>,
}

#[cfg(windows)]
unsafe fn open(path: &Path) -> Result<Library> {
    use libloading::os::windows::{
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, Library as WinLibrary,
    };
    // SAFETY: use the explicit installed DLL path. Resolve dependencies only in
    // the application-provided native directory and Windows system directory.
    Ok(unsafe {
        WinLibrary::load_with_flags(
            path,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    }?
    .into())
}

#[cfg(not(windows))]
unsafe fn open(path: &Path) -> Result<Library> {
    Ok(unsafe { Library::new(path) }?)
}

impl Native {
    pub fn load(path: &Path) -> Result<Arc<Self>> {
        static NATIVE: OnceLock<Arc<Native>> = OnceLock::new();
        static START: Mutex<()> = Mutex::new(());
        let _lock = START.lock().unwrap();
        let path = path.canonicalize().context("找不到 TDLib 原生库。")?;
        if let Some(lib) = NATIVE.get() {
            ensure!(lib.path == path, "TDLib 已从不同目录加载。");
            return Ok(lib.clone());
        }
        // SAFETY: the JSON C API has fixed signatures. The library stays loaded
        // for the lifetime of the receive thread, including process teardown.
        let native = unsafe {
            let handle = open(&path)?;
            let execute: Execute = *handle.get(b"td_execute\0")?;
            execute(c"{\"@type\":\"setLogVerbosityLevel\",\"new_verbosity_level\":0}".as_ptr());
            execute(
                c"{\"@type\":\"setLogStream\",\"log_stream\":{\"@type\":\"logStreamEmpty\"}}"
                    .as_ptr(),
            );
            let response = execute(c"{\"@type\":\"getOption\",\"name\":\"version\"}".as_ptr());
            ensure!(!response.is_null(), "TDLib 未返回版本信息。");
            let value: Value = serde_json::from_slice(CStr::from_ptr(response).to_bytes())?;
            let version = value["value"]
                .as_str()
                .context("TDLib 版本信息无效。")?
                .to_owned();
            Arc::new(Self {
                create: *handle.get(b"td_create_client_id\0")?,
                send: *handle.get(b"td_send\0")?,
                receive: *handle.get(b"td_receive\0")?,
                _handle: handle,
                path,
                version,
                clients: Mutex::default(),
            })
        };
        let receiver = native.clone();
        std::thread::Builder::new()
            .name("tdjson-events".into())
            .spawn(move || receiver.receive_loop())?;
        Ok(NATIVE.get_or_init(|| native).clone())
    }

    fn receive_loop(&self) {
        loop {
            // SAFETY: only this thread calls td_receive. Its borrowed data is
            // deserialized into an owned value before making another call.
            let ptr = unsafe { (self.receive)(0.25) };
            if ptr.is_null() {
                continue;
            }
            let Ok(event) =
                serde_json::from_slice::<Value>(unsafe { CStr::from_ptr(ptr) }.to_bytes())
            else {
                continue;
            };
            let Some(id) = event["@client_id"].as_i64() else {
                continue;
            };
            let target = self
                .clients
                .lock()
                .unwrap()
                .get(&(id as i32))
                .and_then(Weak::upgrade);
            if let Some(client) = target {
                client.dispatch(event);
            }
        }
    }

    pub fn client(self: &Arc<Self>) -> Arc<Client> {
        // SAFETY: td_create_client_id does not require any arguments or pointers.
        let id = unsafe { (self.create)() };
        let client = Arc::new(Client {
            native: self.clone(),
            id,
            next: AtomicU64::new(1),
            state: Mutex::default(),
            waiting: Mutex::default(),
        });
        self.clients
            .lock()
            .unwrap()
            .insert(id, Arc::downgrade(&client));
        client
    }
}

pub(super) struct Client {
    native: Arc<Native>,
    pub id: i32,
    pub state: Mutex<AuthState>,
    next: AtomicU64,
    waiting: Mutex<HashMap<u64, oneshot::Sender<Value>>>,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.native.clients.lock().unwrap().remove(&self.id);
        if !self.state.lock().unwrap().closed {
            let _ = self.send(json!({"@type":"close"}));
        }
    }
}

impl Client {
    fn dispatch(&self, event: Value) {
        if let Some(token) = event["@extra"].as_u64() {
            let sender = self.waiting.lock().unwrap().remove(&token);
            if let Some(tx) = sender {
                let _ = tx.send(event);
            }
            return;
        }
        if event["@extra"] == "me" {
            self.state.lock().unwrap().set_user(&event);
            return;
        }
        match event["@type"].as_str() {
            Some("updateAuthorizationState") => {
                let auth = &event["authorization_state"];
                self.state.lock().unwrap().update(auth);
                if auth["@type"] == "authorizationStateReady" {
                    let _ = self.send(json!({"@type":"getMe","@extra":"me"}));
                } else if auth["@type"] == "authorizationStateClosed" {
                    self.waiting.lock().unwrap().clear();
                }
            }
            Some("updateConnectionState") => {
                self.state.lock().unwrap().set_connection(&event["state"])
            }
            Some("updateDeleteMessages") if event.get("@extra").is_none() => {
                self.state.lock().unwrap().deleted_messages(&event)
            }
            _ => (),
        }
    }

    fn send(&self, request: Value) -> Result<()> {
        let text = CString::new(serde_json::to_vec(&request)?)?;
        // SAFETY: TDLib copies the NUL-terminated request within td_send.
        unsafe {
            (self.native.send)(self.id, text.as_ptr());
        }
        Ok(())
    }

    pub fn begin(self: &Arc<Self>, mut request: Value) -> Result<Pending> {
        ensure!(request["@type"].is_string(), "Telegram 请求格式无效。");
        let token = self.next.fetch_add(1, Ordering::Relaxed);
        request["@extra"] = json!(token);
        let (tx, rx) = oneshot::channel();
        let mut pending = self.waiting.lock().unwrap();
        ensure!(pending.len() < 512, "Telegram 操作较多，请稍后重试。");
        pending.insert(token, tx);
        drop(pending);
        let query = Pending {
            client: self.clone(),
            token,
            rx,
        };
        self.send(request)?;
        Ok(query)
    }

    pub async fn call(self: &Arc<Self>, request: Value) -> Result<Value> {
        self.begin(request)?.wait(Duration::from_secs(25)).await
    }
}

pub(super) struct Pending {
    client: Arc<Client>,
    token: u64,
    rx: oneshot::Receiver<Value>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        // Also called on dropped futures and timeouts. Late responses are ignored.
        self.client.waiting.lock().unwrap().remove(&self.token);
    }
}

fn checked(value: Value) -> Result<Value> {
    if value["@type"] == "error" {
        bail!(TdError::new(&value))
    }
    Ok(value)
}

impl Pending {
    pub async fn wait(mut self, limit: Duration) -> Result<Value> {
        let value = timeout(limit, &mut self.rx)
            .await
            .context("Telegram 请求超时，请检查网络或代理。")?
            .context("Telegram 会话已结束。")?;
        checked(value)
    }

    pub fn poll(&mut self) -> Result<Option<Value>> {
        use oneshot::error::TryRecvError;
        match self.rx.try_recv() {
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Closed) => bail!("Telegram 会话已结束。"),
            Ok(value) => checked(value).map(Some),
        }
    }
}
