#![cfg_attr(
    all(windows, not(debug_assertions), not(test)),
    windows_subsystem = "windows"
)]

mod app;
mod bot_recovery;
#[cfg(test)]
mod browser_test;
mod destination;
mod engine;
mod library;
mod reader;
mod rules;
mod store;
mod tasks;
mod telegram;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, ensure};
use app::{App, Live, uid};
use axum::{
    Json, Router,
    extract::Request,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::Response,
    routing::post,
};
use serde_json::{Value, json};
use std::{
    fs,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tower_http::services::ServeDir;

#[cfg(windows)]
const TDLIB: &str = "tdjson.dll";
#[cfg(target_os = "linux")]
const TDLIB: &str = "libtdjson.so";

#[derive(Clone)]
struct Server {
    app: Arc<App>,
    token: String,
    host: String,
}
async fn api(
    State(server): State<Server>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> (StatusCode, Json<Value>) {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|s| s.to_str().ok())
            .unwrap_or("")
    };
    if header("x-session") != server.token
        || header("host") != server.host
        || headers.contains_key("origin") && header("origin") != format!("http://{}", server.host)
    {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error":"请从本机启动入口重新打开资源台。"})),
        );
    }
    match server.app.call(input).await {
        Ok(v) => (StatusCode::OK, Json(v)),
        Err(e) => (
            StatusCode::BAD_REQUEST,
            Json(json!({"error":e.to_string()})),
        ),
    }
}
async fn local_headers(req: Request, next: Next) -> Response {
    let mut response = next.run(req).await;
    for (k, v) in [
        ("x-content-type-options", "nosniff"),
        ("cache-control", "no-store"),
        ("referrer-policy", "no-referrer"),
        (
            "content-security-policy",
            "default-src 'self'; img-src 'self' blob: data:; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'; object-src 'none'; base-uri 'none'",
        ),
    ] {
        response
            .headers_mut()
            .insert(k, HeaderValue::from_static(v));
    }
    response
}
fn router(state: Server, ui: &Path) -> Router {
    Router::new()
        .route("/api", post(api))
        .fallback_service(ServeDir::new(ui))
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .layer(middleware::from_fn(local_headers))
        .with_state(state)
}
fn open(url: &str) -> Result<()> {
    ensure!(
        url.starts_with("http://127.0.0.1:")
            && url
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ":./#=-".contains(c)),
        "无效的本机地址"
    );
    #[cfg(windows)]
    std::process::Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn()?;
    #[cfg(target_os = "linux")]
    {
        use std::process::{Command, Stdio};
        let mut opener = Command::new("/usr/bin/xdg-open")
            .arg(url)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("无法打开浏览器，请安装 xdg-utils。")?;
        std::thread::spawn(move || {
            let _ = opener.wait();
        });
    }
    Ok(())
}

#[cfg(windows)]
fn profile_dir(base: &Path) -> Result<PathBuf> {
    Ok(base.parent().unwrap_or(base).join("local"))
}

#[cfg(target_os = "linux")]
fn profile_dir(_: &Path) -> Result<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::home_dir()
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".local/share"))
        })
        .context("无法确定用户数据目录，请通过 --home 指定。")?;
    Ok(data.join("telegram-enhance"))
}

fn prepare_profile(root: &Path) -> Result<PathBuf> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(root)
        .context("无法创建本机数据目录，请检查目录权限。")?;
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        let info = root.symlink_metadata()?;
        ensure!(
            info.is_dir()
                && info.uid() == rustix::process::geteuid().as_raw()
                && info.mode() & 0o077 == 0,
            "请使用本人所有、权限为 700 的私有数据目录。"
        );
    }
    Ok(root.canonicalize()?)
}

fn main() -> Result<()> {
    let headless = std::env::args_os().skip(1).any(|arg| arg == "--no-browser");
    let result = run(headless);
    #[cfg(target_os = "linux")]
    if let Err(error) = &result
        && !headless
    {
        let _ = std::process::Command::new("/usr/bin/zenity")
            .args(["--error", "--no-markup", "--title=Telegram 资源台"])
            .arg(format!("--text={error}"))
            .status();
    }
    #[cfg(all(windows, not(debug_assertions)))]
    if let Err(error) = &result
        && !headless
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        let message: Vec<_> = format!("资源台无法运行。\n\n{error}\0")
            .encode_utf16()
            .collect();
        // Both UTF-16 strings are terminated and live for the complete call.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                message.as_ptr(),
                windows_sys::w!("Telegram 资源台"),
                MB_ICONERROR | MB_OK,
            );
        }
    }
    result
}

#[tokio::main]
async fn run(headless: bool) -> Result<()> {
    let exe = std::env::current_exe()?;
    let base = exe.parent().context("应用目录不可用")?;
    let work = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // A release missing its assets must never open the build machine's profile.
    let development = exe.file_stem().is_some_and(|s| s == env!("CARGO_BIN_NAME"))
        && base.starts_with(work.join("target"));
    let (ui, native) = if development {
        (work.join("ui/dist"), work.join("native").join(TDLIB))
    } else {
        (base.join("ui"), base.join(TDLIB))
    };
    if development {
        ensure!(
            ui.join("index.html").is_file(),
            "请先在项目根目录运行 pnpm --dir ui build"
        );
    } else {
        ensure!(
            ui.join("index.html").is_file() && ui.join("assets").is_dir(),
            "找不到完整的 ui 文件夹。请保留发布目录中的程序、{TDLIB} 和 ui，再重新打开。"
        );
    }
    let mut args = std::env::args_os().skip(1);
    let root = if args.any(|a| a == "--home") {
        PathBuf::from(
            args.next()
                .filter(|p| !p.is_empty() && p != "--no-browser")
                .context("请在 --home 后指定数据目录。")?,
        )
    } else if development {
        work.join("local")
    } else {
        profile_dir(base)?
    };
    let root = prepare_profile(&root)?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join("running.lock"))?;
    let marker = root.join("runtime.json");
    if fs2::FileExt::try_lock_exclusive(&lock).is_err() {
        for _ in 0..40 {
            if let Ok(v) = fs::read(&marker)
                && let Ok(v) = serde_json::from_slice::<Value>(&v)
                && let Some(url) = v["url"].as_str()
            {
                if !headless {
                    open(url)?
                }
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        anyhow::bail!("后台已在启动，请稍后再试")
    }
    let _ = fs::remove_file(&marker);
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let host = listener.local_addr()?.to_string();
    let tg = Arc::new(telegram::Telegram::new(root.clone(), native)?);
    let client = Arc::new(Live {
        tg: tg.clone(),
        reader: reader::Reader::new(tg.clone()),
    });
    let app = App::new(root.clone(), client)?;
    let token = uid();
    let url = format!("http://{host}/#token={token}");
    let router = router(
        Server {
            app: app.clone(),
            host,
            token,
        },
        &ui,
    );
    let worker = tokio::spawn(app.clone().worker());
    let monitor = tokio::spawn(app.clone().monitor());
    if tg.status()["hasApiHash"] == true {
        let account = tg.clone();
        tokio::spawn(async move {
            let _ = account.command(json!({"action":"connect"})).await;
        });
    }
    fs::write(
        &marker,
        serde_json::to_vec(&json!({"url":url,"pid":std::process::id()}))?,
    )?;
    if !headless {
        open(&url)?
    }
    let wait = app.clone();
    let result=axum::serve(listener,router).with_graceful_shutdown(async move{
  tokio::select!{
    _=async{while !wait.closed(){tokio::time::sleep(Duration::from_millis(100)).await;}}=>{},
    _=tokio::signal::ctrl_c()=>wait.stop()
  }
 }).await;
    app.stop();
    let _ = tokio::time::timeout(Duration::from_secs(15), async {
        let _ = tokio::join!(worker, monitor);
    })
    .await;
    tg.close().await;
    let _ = fs::remove_file(&marker);
    result?;
    Ok(())
}
