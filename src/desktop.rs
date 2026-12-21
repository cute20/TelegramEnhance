//! Single-profile desktop lifecycle. The Rust worker outlives window visibility.
mod commands;
mod tray;

use crate::{app::App, telegram::Telegram};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    fs, io,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tauri::{
    AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent, async_runtime,
};
use tauri_plugin_notification::NotificationExt;

struct Desktop {
    core: Arc<App>,
    tray: AtomicBool,
    notifications: AtomicBool,
}

const ACTIVATE: &str = "activate.request";

pub fn activate(root: &Path) -> Result<()> {
    match fs::File::create_new(root.join(ACTIVATE)) {
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e).context("无法唤起资源台，请从系统托盘打开。"),
    }
}

fn show(handle: &AppHandle) {
    if let Some(window) = handle.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

async fn watch(handle: AppHandle) {
    let state = handle.state::<Desktop>();
    let core = &state.core;
    let request = core.root.join(ACTIVATE);
    let mut timer = tokio::time::interval(Duration::from_millis(500));
    let mut notify = false;
    while !core.closed() {
        tokio::select! {
            _ = timer.tick() => {
                if request.exists() && fs::remove_file(&request).is_ok() {
                    show(&handle);
                }
                if notify {
                    notify = false;
                    if state.notifications.load(Ordering::Acquire)
                        && let Ok(session) = core.remote.session()
                        && let Ok(summary) = core.summary(&session)
                        && summary["pending"] == 0 {
                        let _ = handle.notification().builder()
                            .title("Telegram 资源台")
                            .body("当前队列中的下载已完成。").show();
                    }
                }
            }
            _ = core.batch_finished.notified() => notify = state.notifications.load(Ordering::Acquire),
        }
    }
}

fn setup(handle: &AppHandle, custom: bool, hidden: bool) -> Result<()> {
    let state = handle.state::<Desktop>();
    let tray = tray::install(handle, custom).is_ok();
    state.tray.store(tray, Ordering::Release);
    let data = state.core.root.join("webview");
    fs::create_dir_all(&data)?;
    WebviewWindowBuilder::new(handle, "main", WebviewUrl::App("index.html".into()))
        .title("Telegram 资源台")
        .inner_size(1280., 820.)
        .min_inner_size(760., 520.)
        .center()
        .data_directory(data)
        .visible(!hidden || !tray)
        .on_navigation(|url| {
            url.port().is_none()
                && matches!(url.path(), "/" | "/index.html")
                && matches!(
                    (url.scheme(), url.host_str()),
                    ("tauri", Some("localhost")) | ("http", Some("tauri.localhost"))
                )
        })
        .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
        .build()
        .context("无法创建应用窗口，请检查系统 WebView 运行环境。")?;
    async_runtime::spawn(watch(handle.clone()));
    Ok(())
}

pub fn run(core: Arc<App>, tg: Arc<Telegram>, custom: bool, hidden: bool) -> Result<()> {
    let notifications = core
        .db
        .read("_", |tx| tx.get::<bool>("config", "notifications"))?
        .unwrap_or(false);
    let builder = tauri::Builder::default().plugin(tauri_plugin_notification::init());
    #[cfg(target_os = "linux")]
    let builder = builder.plugin(
        tauri_plugin_autostart::Builder::new()
            .app_name("TelegramEnhance")
            .arg("--tray")
            .build(),
    );
    let (send_error, error) = std::sync::mpsc::channel();
    let app = builder
        .manage(Desktop {
            core: core.clone(),
            tray: AtomicBool::new(false),
            notifications: AtomicBool::new(notifications),
        })
        .invoke_handler(tauri::generate_handler![
            commands::desk_api,
            commands::pick_directory,
            commands::open_telegram
        ])
        .setup(move |app| {
            if let Err(e) = setup(app.handle(), custom, hidden) {
                let _ = send_error.send(e);
                app.handle().exit(1);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if !window.state::<Desktop>().tray.load(Ordering::Acquire) || window.hide().is_err()
                {
                    let _ = window.app_handle().emit("desk-request-quit", ());
                }
            }
        })
        .build(tauri::generate_context!())?;

    let worker = async_runtime::spawn(core.clone().worker());
    let monitor = async_runtime::spawn(core.clone().monitor());
    if tg.status()["hasApiHash"] == true {
        let account = tg.clone();
        async_runtime::spawn(async move {
            let _ = account.command(json!({"action":"connect"})).await;
        });
    }
    let exit = app.run_return(|_, _| {});
    core.stop();
    async_runtime::block_on(async {
        let _ = tokio::time::timeout(Duration::from_secs(15), async {
            let _ = tokio::join!(worker, monitor);
        })
        .await;
        tg.close().await;
    });
    if let Ok(error) = error.try_recv() {
        return Err(error);
    }
    ensure!(exit == 0, "应用异常退出，错误码 {exit}");
    Ok(())
}
