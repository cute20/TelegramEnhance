# Telegram 资源台前端

Vue 3、TypeScript 和 Vite 构建独立页面。静态产物在 `dist/`，由上级目录的 Rust 服务提供。请从程序启动入口进入。直接打开静态 HTML 或单独运行 Vite 没有本机服务凭证。

## 本地验证

进入仓库的 `ui` 目录，使用支持 TypeScript 类型擦除的 Node.js 和项目指定的 pnpm 版本。

```powershell
pnpm.cmd install --frozen-lockfile
pnpm.cmd test
pnpm.cmd build
python test/browser.py
python test/continuity.py
python test/library_recovery.py
python test/rule_posts.py
python test/task_recovery.py
```

构建会先执行 Vue 类型检查。浏览器测试需 Python 3.10+ 和 Playwright，可用 `python -m pip install playwright` 安装。测试优先使用 Windows 默认安装路径下的 Chrome。其他环境先执行 `python -m playwright install chromium`。

浏览器测试读取构建产物并拦截全部页面请求，使用临时的模拟账号和文件。无需启动后端，不访问 Telegram，也不会读写真实的账号、下载或缓存目录。测试覆盖登录流程、双草稿、订阅编辑、仅主帖下载、创建结果丢失后的查询、批量暂停与恢复、机器人入口补充、部分收录失败重试、窄屏布局和账号切换。测试不验证真实的 Telegram 连接、文件传输与代理可用性。
