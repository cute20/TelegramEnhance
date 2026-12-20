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
    std::process::Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn()?;
    Ok(())
}
#[tokio::main]
async fn main() -> Result<()> {
    let exe = std::env::current_exe()?;
    let base = exe.parent().context("应用目录不可用")?;
    let portable = base.join("ui/index.html").exists();
    let work = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let ui = if portable {
        base.join("ui")
    } else {
        work.join("ui/dist")
    };
    let native = if portable {
        base.join("tdjson.dll")
    } else {
        work.join("native/tdjson.dll")
    };
    let args = std::env::args().collect::<Vec<_>>();
    let headless = args.iter().any(|a| a == "--no-browser");
    let root = args
        .windows(2)
        .find(|pair| pair[0] == "--home")
        .map(|p| PathBuf::from(&p[1]))
        .unwrap_or_else(|| {
            if portable {
                base.parent().unwrap_or(base).join("local")
            } else {
                work.join("local")
            }
        });
    ensure!(ui.join("index.html").is_file(), "请先构建下载版前端");
    fs::create_dir_all(&root)?;
    let root = root.canonicalize()?;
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
