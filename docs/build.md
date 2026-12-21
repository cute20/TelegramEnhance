# 构建与验证

[返回首页](../README.md) · [使用指南](guide.md) · [前端说明](../ui/README.md) · [桌面接口](../API.md) · [第三方依赖](../NOTICE.md)

桌面版使用 Rust 连接 Telegram、管理任务并写入文件。Tauri 2 在独立窗口中加载内嵌的 Vue 3 界面。启动时不会打开浏览器或监听本机服务端口。

## 开发环境

在 Windows x64 上安装 Rust stable、Node.js 22.12+ 和 pnpm 11。根据 Rust 工具链准备对应的编译工具。

- **MSVC** 需要 C++ 构建工具和 Windows SDK。
- **GNU** 需要 MinGW 的 `windres`。可将其加入 `PATH`，将 w64devkit 放在与 `CARGO_HOME` 同级的目录，或指定 `W64DEVKIT_HOME`。

## 本地运行

在项目根目录打开 PowerShell。首次运行或修改前端代码后，请先准备开发资源。仅修改 Rust 代码时，可直接执行第二行。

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

**Windows** 脚本运行测试，下载并校验 NSIS 和 WebView2 引导程序，然后构建安装包。安装更新前先在侧栏点「退出应用」。

**Ubuntu** 脚本通过 rustup 添加 Linux 编译目标，下载并校验 Zig、[cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild)、[nFPM](https://nfpm.goreleaser.com/docs/configuration/)、GTK/WebKitGTK 交叉编译依赖和 Linux 版 TDLib。工具缓存在 `target\ubuntu`，无需安装 Ubuntu、WSL 或 Docker。交叉编译不会运行 Ubuntu 程序，也不会更新 Windows 发布目录。

## 测试

准备开发资源后，可单独运行前端和 Rust 测试。

```powershell
pnpm.cmd --dir ui test
cargo test --locked
```

测试使用隔离目录和模拟的 Telegram 回执，无需正式账号。原生测试覆盖加载、授权准备、本机模拟代理握手和关闭。真实频道权限与机器人响应需登录后核验。

### 界面与桌面集成

需要 Python 3.10+、Playwright 和 Chrome 或 Playwright Chromium。前七个脚本通过模拟桌面命令验证交互。`desktop_workflow` 使用真实的 Rust 工作线程和文件写入，仅模拟 Telegram 网络。

```powershell
python ui/test/browser.py
python ui/test/continuity.py
python ui/test/gallery.py
python ui/test/library_recovery.py
python ui/test/rule_posts.py
python ui/test/task_recovery.py
python ui/test/task_groups.py
cargo test --locked desktop_workflow -- --ignored --nocapture
```

生成 Windows 安装包后，在临时目录模拟安装布局，检查内嵌界面、原生通信、托盘、单实例和退出。

```powershell
python tests/packaged.py
```
