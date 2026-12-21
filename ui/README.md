# Telegram 资源台前端

桌面窗口使用 Vue 3 和 TypeScript。Vite 把界面构建到 `dist/`，Tauri 2 将它嵌入应用。使用时直接启动桌面程序，版本号在「设置 → 应用信息」中查看。

界面通过 `desk_api` 调用 Rust，使用 `pick_directory` 选择文件夹，使用 `open_telegram` 打开外部链接。托盘的退出菜单和没有托盘时的窗口关闭操作都会触发 `desk-request-quit`，与侧栏共用退出确认。应用退出后，重新启动可继续未完成的下载。

## 本地验证

进入仓库的 `ui` 目录，使用支持 TypeScript 类型擦除的 Node.js 和项目指定的 pnpm 版本。

```powershell
pnpm.cmd install --frozen-lockfile
pnpm.cmd test
pnpm.cmd build
python test/browser.py
python test/continuity.py
python test/gallery.py
python test/library_recovery.py
python test/rule_posts.py
python test/task_groups.py
python test/task_recovery.py
```

构建会先执行 Vue 类型检查。界面测试需 Python 3.10+ 和 Playwright，可用 `python -m pip install playwright` 安装。测试优先使用 Windows 默认安装路径下的 Chrome。其他环境先执行 `python -m playwright install chromium`。

上述脚本使用 Playwright 从本地构建产物加载界面，注入 `test/desktop.js` 模拟桌面命令和托盘事件。测试通过 `page.expose_function` 直接调用 Python 中的模拟处理函数，无需启动服务器。测试使用模拟账号和文件，不访问 Telegram，也不会读写真实的账号、下载或缓存目录。

测试覆盖目录选择和取消、Telegram 跳转、托盘退出确认、登录流程、双草稿、订阅编辑、下载批次分组、断点迁移、创建结果丢失后的查询、媒体浏览、窄屏布局和账号切换。系统托盘、文件选择器、外部应用的实际启动及 Telegram 连接需要在桌面包中单独验证。
