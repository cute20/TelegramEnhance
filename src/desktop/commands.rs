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

// Never expose a general purpose shell or URL opener to web content.
fn allowed_link(url: &str) -> bool {
    static LINKS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"\A(?:https://my\.telegram\.org/?|",
            r"https://t\.me/c/[1-9][0-9]{0,18}/[1-9][0-9]{0,18}(?:\?(?:single|comment=[1-9][0-9]{0,18}))?|",
            r"tg://privatepost\?channel=[1-9][0-9]{0,18}&post=[1-9][0-9]{0,18}(?:&(?:single|comment=[1-9][0-9]{0,18}))?)\z"
        )).unwrap()
    });
    LINKS.is_match(url)
}

#[tauri::command]
pub(super) async fn open_telegram(url: String) -> Result<(), String> {
    if !allowed_link(&url) {
        return Err("无法识别这个 Telegram 链接。".into());
    }
    #[cfg(windows)]
    let opened = {
        use std::ptr::{null, null_mut};
        use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
        let target: Vec<u16> = url.encode_utf16().chain([0]).collect();
        // SAFETY: target is NUL terminated, remains live and is passed as one URI.
        let result = unsafe {
            ShellExecuteW(
                null_mut(),
                windows_sys::w!("open"),
                target.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            )
        };
        result as isize > 32
    };
    #[cfg(target_os = "linux")]
    let opened = tokio::process::Command::new("/usr/bin/xdg-open")
        .arg(url)
        .status()
        .await
        .is_ok_and(|s| s.success());
    if opened {
        Ok(())
    } else {
        Err("无法打开链接，请检查系统默认应用。".into())
    }
}

#[test]
fn only_known_telegram_destinations_are_allowed() {
    for link in [
        "https://my.telegram.org",
        "https://t.me/c/123/42",
        "https://t.me/c/123/42?single",
        "tg://privatepost?channel=123&post=42&comment=15",
    ] {
        assert!(allowed_link(link), "{link}");
    }
    for link in [
        "file:///tmp/file",
        "https://my.telegram.org.evil/",
        "https://t.me/c/1/2?next=x",
        "https://t.me/c/1/2\n",
        "tg://privatepost?channel=1&post=2&exec=x",
    ] {
        assert!(!allowed_link(link), "{link}");
    }
}
