fn main() {
    #[cfg(all(windows, target_env = "gnu"))]
    {
        // Scope MinGW to the resource compiler. Exposing its gcc to Cargo
        // would override rustup's matching self-contained GNU linker.
        use std::{env, path::PathBuf};
        println!("cargo:rerun-if-env-changed=W64DEVKIT_HOME");
        let tools = env::var_os("W64DEVKIT_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                Some(
                    PathBuf::from(env::var_os("CARGO_HOME")?)
                        .parent()?
                        .join("w64devkit"),
                )
            });
        if let Some(bin) = tools.map(|path| path.join("bin"))
            && bin.join("windres.exe").is_file()
        {
            let path = env::var_os("PATH").unwrap_or_default();
            let paths = std::iter::once(bin).chain(env::split_paths(&path));
            // SAFETY: this Windows-only build script has not started any threads.
            unsafe { env::set_var("PATH", env::join_paths(paths).unwrap()) }
        }
    }
    #[cfg(feature = "native-gui")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=icons/icon.ico");
        tauri_winres::WindowsResource::new()
            .set_icon("icons/icon.ico")
            .set("ProductName", "TelegramEnhance")
            .set("FileDescription", "Telegram 资源台")
            .set("ProductVersion", env!("CARGO_PKG_VERSION"))
            .compile()
            .expect("无法生成 Windows 图标和版本信息");
    }
    #[cfg(not(feature = "native-gui"))]
    {
        println!("cargo:rerun-if-changed=ui/dist");
        tauri_build::build();
    }
}
