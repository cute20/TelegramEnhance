use super::Desktop;
use serde_json::{Value, json};
use std::{path::Path, sync::atomic::Ordering};
use tauri::{AppHandle, State};

#[tauri::command]
pub(super) async fn desk_api(
    input: Value,
    state: State<'_, Desktop>,
    handle: AppHandle,
) -> Result<Value, String> {
    let status = input["action"] == "status";
    let quit = input["action"] == "quit";
    let mut reply = state.core.call(input).await.map_err(|e| e.to_string())?;
    if status {
        reply["trayAvailable"] = json!(state.tray.load(Ordering::Acquire));
    }
    if quit {
        handle.exit(0);
    }
    Ok(reply)
}

#[tauri::command]
pub(super) async fn pick_directory(
    current: String,
    window: tauri::WebviewWindow,
) -> Result<Option<String>, String> {
    let start = Path::new(&current);
    let existing = start.is_absolute() && start.is_dir();
    #[cfg(windows)]
    {
        let mut dialog = rfd::AsyncFileDialog::new()
            .set_title("选择保存目录")
            .set_parent(&window);
        if existing {
            dialog = dialog.set_directory(start);
        }
        let folder = dialog.pick_folder().await;
        Ok(folder.map(|f| f.path().to_string_lossy().into_owned()))
    }
    #[cfg(target_os = "linux")]
    {
        let _ = window;
        let mut command = tokio::process::Command::new("/usr/bin/zenity");
        command.args(["--file-selection", "--directory", "--title=选择保存目录"]);
        if existing {
            command.arg(format!("--filename={}/", current.trim_end_matches('/')));
        }
        match command.output().await {
            Ok(out) if out.status.success() => {
                let path = String::from_utf8(out.stdout).map_err(|_| "请选择 UTF-8 目录")?;
                Ok(Some(path.strip_suffix('\n').unwrap_or(&path).to_owned()))
            }
            Ok(out) if out.status.code() == Some(1) => Ok(None),
            _ => Err("无法打开目录选择器，请手动填写保存目录。".into()),
        }
    }
}

#[tauri::command]
pub(super) async fn open_telegram(url: String) -> Result<(), String> {
    crate::links::open_telegram(url).await
}
