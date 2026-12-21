# TelegramEnhance 下载版依赖

应用源码沿用仓库的 Apache-2.0 许可。Rust 依赖与版本在 Cargo.lock，旧版界面的依赖记录在 ui/pnpm-lock.yaml。

Windows x64 和 Ubuntu amd64 的 Telegram 原生组件来自 [TDLib](https://github.com/tdlib/td/tree/ba53e6aefe05047ca11c476bfad519c5d580e7d5) 1.8.72，使用 [Boost Software License 1.0](https://github.com/tdlib/td/blob/ba53e6aefe05047ca11c476bfad519c5d580e7d5/LICENSE_1_0.txt)。通过 [prebuilt-tdlib](https://github.com/eilvelia/tdl/tree/main/packages/prebuilt-tdlib) 的 win32-x64 和 linux-x64-glibc 包取得二进制文件。下载校验分别在 native.ps1 和 packaging/ubuntu/build.ps1，发布包附带原生组件包的独立许可声明。TelegramEnhance 为独立第三方客户端。

主要组件包括 [Tokio](https://github.com/tokio-rs/tokio)、[egui](https://github.com/emilk/egui)、[winit](https://github.com/rust-windowing/winit)、[egui_software_backend](https://github.com/DGriffin91/egui_software_backend)、[softbuffer](https://github.com/rust-windowing/softbuffer)、[redb](https://github.com/cberner/redb)、[Serde](https://github.com/serde-rs/serde)、[tray-icon](https://github.com/tauri-apps/tray-icon)。Windows 安装包由 [NSIS](https://nsis.sourceforge.io/) 制作。Ubuntu 使用系统字体与桌面服务。发布给其他用户前需核对全部依赖及原生库对应版本的分发声明。
