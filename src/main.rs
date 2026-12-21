#![cfg_attr(
    all(windows, not(debug_assertions), not(test)),
    windows_subsystem = "windows"
)]

mod app;
mod bot_recovery;
mod desktop;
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
#[cfg(test)]
mod workflow_test;

use anyhow::{Context, Result, ensure};
use app::{App, Live};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};
#[cfg(windows)]
const TDLIB: &str = "tdjson.dll";
#[cfg(target_os = "linux")]
const TDLIB: &str = "libtdjson.so";

#[cfg(windows)]
fn profile_dir(base: &Path) -> Result<PathBuf> {
    if !base.join("installed.flag").is_file() {
        return Ok(base.parent().unwrap_or(base).join("local"));
    }
    let data = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("无法定位本机用户目录")?)
        .join("TelegramEnhance");
    let file = data.join("profile.txt");
    match fs::read_to_string(file) {
        Ok(text) => {
            let path = PathBuf::from(text.trim_start_matches('\u{feff}').trim());
            ensure!(
                path.is_absolute() && path.join("workspace.redb").is_file(),
                "找不到安装时选择的数据目录。请检查磁盘、workspace.redb 和 %LOCALAPPDATA%\\TelegramEnhance\\profile.txt 中的路径。"
            );
            Ok(path)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(data.join("data")),
        Err(e) => Err(e).context("无法读取数据目录设置"),
    }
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
    let result = run();
    #[cfg(target_os = "linux")]
    if let Err(error) = &result {
        let _ = std::process::Command::new("/usr/bin/zenity")
            .args(["--error", "--no-markup", "--title=Telegram 资源台"])
            .arg(format!("--text={error}"))
            .status();
    }
    #[cfg(all(windows, not(debug_assertions)))]
    if let Err(error) = &result {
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

fn run() -> Result<()> {
    let exe = std::env::current_exe()?;
    let base = exe.parent().context("应用目录不可用")?;
    let work = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let development = exe.file_stem().is_some_and(|s| s == env!("CARGO_BIN_NAME"))
        && base.starts_with(work.join("target"));
    let mut args = std::env::args_os().skip(1);
    let custom = args.any(|a| a == "--home");
    let root = if custom {
        PathBuf::from(
            args.next()
                .filter(|p| !p.is_empty() && p != "--tray")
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
    if let Err(error) = fs2::FileExt::try_lock_exclusive(&lock) {
        if error.raw_os_error() != fs2::lock_contended_error().raw_os_error() {
            return Err(error).context("无法锁定数据目录。");
        }
        return desktop::activate(&root);
    }
    // Retire the previous browser launcher token only once we hold the lock.
    let _ = fs::remove_file(root.join("runtime.json"));
    let native = if development {
        work.join("native")
    } else {
        base.to_owned()
    }
    .join(TDLIB);
    let tg = Arc::new(telegram::Telegram::new(root.clone(), native)?);
    let client = Arc::new(Live {
        tg: tg.clone(),
        reader: reader::Reader::new(tg.clone()),
    });
    let app = App::new(root, client)?;
    desktop::run(
        app,
        tg,
        custom,
        std::env::args_os().skip(1).any(|a| a == "--tray"),
    )
}
