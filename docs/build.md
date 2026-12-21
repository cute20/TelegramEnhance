# 构建与验证

[返回首页](../README.md) · [使用指南](guide.md) · [桌面接口](../API.md) · [第三方依赖](../NOTICE.md)

桌面版使用 Rust 连接 Telegram、管理任务并写入文件。界面使用 egui、winit 和 softbuffer。默认构建无需 Node.js、WebView2 或 WebKitGTK。托盘启动时不会创建窗口，关闭窗口时释放渲染器和图片纹理。

## 开发环境

在 Windows x64 上安装 Rust stable。根据 Rust 工具链准备对应的编译工具。

- **MSVC** 需要 C++ 构建工具和 Windows SDK。
- **GNU** 需要 MinGW 的 `windres`。可将其加入 `PATH`，将 w64devkit 放在与 `CARGO_HOME` 同级的目录，或指定 `W64DEVKIT_HOME`。

## 本地运行

在项目根目录打开 PowerShell。首次运行先准备 TDLib，此后直接使用 Cargo。

```powershell
.\build.cmd -PrepareOnly
cargo run --locked
```

开发版默认使用项目下的 `local`，与安装版的数据隔离。需要独立测试时可运行 `cargo run --locked -- --home "D:\TestDesk"`。

## 打包

两个脚本都在 Windows 上运行，可从项目根目录执行或双击对应脚本。

| 目标平台 | 命令 | 产物 |
| --- | --- | --- |
| Windows x64 | `.\build.cmd` | `out-windows\TelegramEnhance_<版本>_x64-setup.exe` |
| Ubuntu 桌面版 amd64 | `.\build-ubuntu.cmd` | `out-ubuntu\telegram-enhance_<版本>-1_amd64.deb` |

**Windows** 脚本运行测试，下载并校验 NSIS，然后构建安装包。安装更新前先在侧栏点「退出应用」。

**Ubuntu** 脚本通过 rustup 添加 Linux 编译目标，下载并校验 Zig、[cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild)、[nFPM](https://nfpm.goreleaser.com/docs/configuration/) 和 Linux 版 TDLib。工具缓存在 `target\ubuntu`，无需安装 Ubuntu、WSL 或 Docker。交叉编译不会运行 Ubuntu 程序，也不会更新 Windows 发布目录。

## 测试

```powershell
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
python tests/packaged.py
```

前两条检查 Rust 代码和原生界面。原生工作区测试使用模拟账号和临时数据库，渲染各个页面并检查账号切换时的回执隔离。将环境变量 `NATIVE_TEST_SCREENSHOTS` 设为 `1` 可将测试截图输出到 `target/native-preview`。

最后一条需要 Windows、Python 3 和已构建的 release 程序。脚本在临时目录中模拟安装布局，检查 TDLib、单实例、托盘启动、关闭与重新打开窗口、退出和私有工作集。测试不使用真实账号，无法代表登录并下载时的内存占用。

## 旧版兼容

2.5 的 Tauri 和 Vue 界面仍可按需编译，默认构建不包含它们。仅在需要对照旧版时准备 Node.js 22.12+ 和 pnpm 11，再执行以下命令。不要将旧界面的开发程序交给原生安装脚本。

```powershell
pnpm.cmd --dir ui install --frozen-lockfile
pnpm.cmd --dir ui build
cargo run --locked --no-default-features --features custom-protocol
```
