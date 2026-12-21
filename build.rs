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
    println!("cargo:rerun-if-changed=ui/dist");
    tauri_build::build();
}
