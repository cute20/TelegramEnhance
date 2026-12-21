use super::{Desktop, show};
use anyhow::{Context, Result};
use std::sync::atomic::Ordering;
use tauri::{
    AppHandle, Emitter, Manager,
    menu::{CheckMenuItem, Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};

#[cfg(windows)]
fn autostart(_: &AppHandle, change: Option<bool>) -> Result<bool> {
    use windows_registry::CURRENT_USER;
    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const NAME: &str = "TelegramEnhance";
    let command = format!("\"{}\" --tray", std::env::current_exe()?.display());
    let enabled = CURRENT_USER
        .open(RUN)
        .and_then(|key| key.get_string(NAME))
        .is_ok_and(|value| value == command);
    if let Some(requested) = change
        && requested != enabled
    {
        let key = CURRENT_USER.create(RUN)?;
        if requested {
            key.set_string(NAME, command)?;
        } else {
            key.remove_value(NAME)?;
        }
        return Ok(requested);
    }
    Ok(enabled)
}

#[cfg(target_os = "linux")]
fn autostart(handle: &AppHandle, change: Option<bool>) -> Result<bool> {
    use tauri_plugin_autostart::ManagerExt;
    let launcher = handle.autolaunch();
    match change {
        Some(true) => launcher.enable()?,
        Some(false) => launcher.disable()?,
        None => (),
    }
    Ok(launcher.is_enabled()?)
}

pub(super) fn install(handle: &AppHandle, custom: bool) -> Result<()> {
    let state = handle.state::<Desktop>();
    let open = MenuItem::with_id(handle, "open", "打开资源台", true, None::<&str>)?;
    let quit = MenuItem::with_id(handle, "quit", "退出应用…", true, None::<&str>)?;
    let startup = CheckMenuItem::with_id(
        handle,
        "startup",
        "登录系统后在后台启动",
        !custom,
        !custom && autostart(handle, None).unwrap_or(false),
        None::<&str>,
    )?;
    let notify = CheckMenuItem::with_id(
        handle,
        "notify",
        "下载完成时通知",
        true,
        state.notifications.load(Ordering::Acquire),
        None::<&str>,
    )?;
    let menu = Menu::with_items(handle, &[&open, &startup, &notify, &quit])?;
    TrayIconBuilder::new()
        .icon(
            handle
                .default_window_icon()
                .context("找不到应用图标")?
                .clone(),
        )
        .tooltip("Telegram 资源台")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                show(tray.app_handle());
            }
        })
        .on_menu_event(move |handle, event| match event.id().as_ref() {
            "open" => show(handle),
            "startup" if !custom => {
                if let Ok(value) = startup.is_checked() {
                    let enabled = autostart(handle, Some(value)).unwrap_or(!value);
                    let _ = startup.set_checked(enabled);
                }
            }
            "notify" => {
                let state = handle.state::<Desktop>();
                if let Ok(value) = notify.is_checked() {
                    if state
                        .core
                        .db
                        .write("_", |tx| tx.put("config", "notifications", &value))
                        .is_ok()
                    {
                        state.notifications.store(value, Ordering::Release);
                    } else {
                        let _ = notify.set_checked(!value);
                    }
                }
            }
            "quit" => {
                show(handle);
                let _ = handle.emit("desk-request-quit", ());
            }
            _ => (),
        })
        .build(handle)?;
    Ok(())
}
