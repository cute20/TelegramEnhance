# Telegram 资源台界面规范

桌面把主导航固定在左侧，把账号与项目操作放在侧栏底部。窄屏用顶部导航和底部项目操作，主内容从当前页面的工具栏开始。页面标题保留给辅助技术。

## 设计变量

共享变量与组件样式定义在 `frontend/src/style.css`，工作台和设置页的布局定义在 `frontend/src/theme.css`。

| 变量 | 用法 |
| --- | --- |
| `--canvas`、`--surface`、`--nav` | 页面底色、卡片与弹窗、导航 |
| `--ink`、`--muted`、`--subtle-text` | 标题与正文、可读的辅助信息、占位符 |
| `--accent`、`--accent-wash` | 主操作、筛选和导航选中状态 |
| `--success`、`--warning`、`--danger` 及对应浅背景 | 成功、需要处理、失败。配合文字说明 |
| `--text-xs` 到 `--text-heading` | 12、13、14、18px。中文用系统字体回退，数字列使用等宽数字 |
| `--space-1` 到 `--space-6` | 4、8、12、16、24、32px |
| `--control-radius`、`--radius`、`--dialog-radius` | 控件 6px、面板 10px、对话框 12px |
| `--icon-sm`、`--icon-control`、`--icon-base` | 14、16、18px。图标使用 `AppIcon.vue`，旁边有文字时从辅助技术中隐藏 |
| `--motion-fast`、`--motion-standard` | 140、200ms。用于颜色、边框与进度，尊重减少动态效果设置 |

## 组件用法

- `.btn` 和 `.input` 提供共同的边框、焦点和禁用态。主按钮用 `.primary`，低强调动作使用 `.quiet`，后果严重的操作在确认时使用 `.danger`。只有图标的按钮需要无障碍名称。
- `.section-tabs` 用于切换页面分组，`.segmented` 用于切换筛选或展示方式。选中项同时提供 `aria-pressed` 或 `aria-current`。窄屏允许换行，从侧栏移出的项目操作至少 44px 高。
- `.data-table` 统一表格的列标题、分隔线和悬停态。保留表头语义，空间不足时按行折叠。资源卡限制最大宽度，封面预留 16∶9 位置。
- `.app-dialog` 提供边框、遮罩与阴影。`RuleFormDialog.vue` 负责长表单的滚动、标题栏、操作区和关闭后的焦点恢复。
- `.notice` 表达操作反馈与错误，`.empty-panel` 表达无数据或首次加载。空状态保留与当前任务相关的信息。读取进度用 `role="status"`，需立即注意的失败用 `role="alert"`。
