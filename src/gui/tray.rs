//! The tray owns its event loop, independently of any open GUI window.
use super::{Event, Wake};
use crate::app::App;
use anyhow::Result;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use tray_icon::{
    TrayIconBuilder,
    menu::{CheckMenuItem, Menu, MenuEvent, MenuItem},
};

#[cfg(windows)]
fn autostart(change: Option<bool>) -> Result<bool> {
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
fn autostart(change: Option<bool>) -> Result<bool> {
    use std::{env, fs, path::PathBuf};
    let config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| env::home_dir().map(|p| p.join(".config")))
        .ok_or_else(|| anyhow::anyhow!("找不到配置目录"))?;
    let dir = config.join("autostart");
    let file = dir.join("TelegramEnhance.desktop");
    match change {
        Some(true) => {
            fs::create_dir_all(dir)?;
            let exe = env::current_exe()?;
            let exe = exe
                .to_str()
                .filter(|p| !p.contains(['\n', '\r', '"', '\x60', '$', '\\', '%']))
                .ok_or_else(|| anyhow::anyhow!("请将程序放在普通路径中"))?;
            fs::write(
                &file,
                format!(
                    "[Desktop Entry]\nType=Application\nName=TelegramEnhance\nExec=\"{exe}\" --tray\n"
                ),
            )?;
        }
        Some(false) if file.is_file() => fs::remove_file(&file)?,
        _ => {}
    }
    Ok(file.is_file())
}

pub(super) fn start(core: Arc<App>, wake: Wake, custom: bool, notify: Arc<AtomicBool>) -> bool {
    let (tx, rx) = mpsc::sync_channel(1);
    let _ = std::thread::Builder::new()
        .name("tray".into())
        .spawn(move || -> Result<()> {
            let open = MenuItem::with_id("open", "打开资源台", true, None);
            let startup = CheckMenuItem::with_id(
                "startup",
                "登录系统后在后台启动",
                !custom,
                !custom && autostart(None).unwrap_or(false),
                None,
            );
            let complete = CheckMenuItem::with_id(
                "notify",
                "下载完成时通知",
                true,
                notify.load(Ordering::Acquire),
                None,
            );
            let quit = MenuItem::with_id("quit", "退出应用…", true, None);
            let menu = Menu::with_items(&[&open, &startup, &complete, &quit])?;
            let image = super::icon();
            let icon = tray_icon::Icon::from_rgba(image.rgba, image.width, image.height)?;
            let _tray = TrayIconBuilder::new()
                .with_icon(icon)
                .with_tooltip("Telegram 资源台")
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .build()?;
            tx.send(())?;
            loop {
                #[cfg(windows)]
                {
                    use windows_sys::Win32::UI::WindowsAndMessaging::{
                        DispatchMessageW, GetMessageW, MSG, TranslateMessage,
                    };
                    let mut msg = MSG::default();
                    // SAFETY: this thread owns the tray HWND; msg lives through dispatch.
                    unsafe {
                        if GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) <= 0 {
                            break;
                        }
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                #[cfg(target_os = "linux")]
                std::thread::sleep(std::time::Duration::from_millis(200));
                if core.closed() {
                    break;
                }
                for event in tray_icon::TrayIconEvent::receiver().try_iter() {
                    if matches!(
                        event,
                        tray_icon::TrayIconEvent::Click {
                            button: tray_icon::MouseButton::Left,
                            button_state: tray_icon::MouseButtonState::Up,
                            ..
                        }
                    ) {
                        wake.send(Event::Show);
                    }
                }
                for event in MenuEvent::receiver().try_iter() {
                    match event.id().as_ref() {
                        "open" => wake.send(Event::Show),
                        "quit" => wake.send(Event::Quit),
                        "startup" if !custom => {
                            let requested = startup.is_checked();
                            startup.set_checked(autostart(Some(requested)).unwrap_or(!requested));
                        }
                        "notify" => {
                            let on = complete.is_checked();
                            if core
                                .db
                                .write("_", |t| t.put("config", "notifications", &on))
                                .is_ok()
                            {
                                notify.store(on, Ordering::Release);
                            } else {
                                complete.set_checked(!on);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Ok(())
        });
    rx.recv().is_ok()
}

pub(super) fn report_display_error(reason: &str) {
    let message = format!("无法显示资源台窗口。后台任务仍在运行，可从托盘重新打开。\n{reason}");
    #[cfg(windows)]
    rfd::MessageDialog::new()
        .set_title("Telegram 资源台")
        .set_description(message)
        .set_level(rfd::MessageLevel::Error)
        .show();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("/usr/bin/zenity")
        .args(["--error", "--no-markup", "--title=Telegram 资源台"])
        .arg(format!("--text={message}"))
        .status();
}

pub(super) fn confirm_exit() -> bool {
    #[cfg(windows)]
    {
        use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
        MessageDialog::new()
            .set_title("退出 Telegram 资源台？")
            .set_description("退出将停止下载和订阅检查，已保存的进度将在下次启动时恢复。")
            .set_level(MessageLevel::Info)
            .set_buttons(MessageButtons::YesNo)
            .show()
            == MessageDialogResult::Yes
    }
    #[cfg(target_os = "linux")]
    std::process::Command::new("/usr/bin/zenity")
        .args([
            "--question",
            "--title=退出 Telegram 资源台？",
            "--text=退出将停止下载和订阅检查，保留已保存的进度。",
        ])
        .status()
        .is_ok_and(|s| s.success())
}
