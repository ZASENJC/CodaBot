# Work、Harness、Science 与 News 模块包

[返回仓库总纲](../../AGENTS.md) · 本页是总纲的强制细则，路径以仓库根为准。共享边界、宿主接口版本与各模块说明见[双端模块边界](../moduleBoundaries.md)。

## 模块装配

| 模块 | 前端包 | 页面 | 加载入口（`apps/desktop/ui/src/lib/`） | 注入的宿主接口 |
| --- | --- | --- | --- | --- |
| Work | `packages/workbench`（`@coda/workbench`） | `/work`、`/workbench`、`/workspace` | `workbench.ts` 的 `loadWorkbench()` | `WorkbenchHost` |
| Harness | `packages/harness`（`@coda/harness`） | `/harness` | `harness.ts` 的 `loadHarness()` | `HarnessHost` |
| Science | `packages/science`（`@coda/science`） | `/science` | `science.ts` 的 `loadScience()` | `ScienceHost` |
| News | `packages/news`（`@coda/news`） | `/news` 与全局伴随抽屉 | `news.ts` 的 `loadNews()` | `NewsHost` |

- 宿主 `apps/desktop/ui` 只保留 Coda 与多方共用组件，只经上表的公开入口加载模块，不导入内部文件。Coda 不依赖模块包内部实现，只经页面控制接口调用。
- 模块包互不导入，也不导入 `apps/*` 或 `services/*`，联动经宿主转接。共享能力只经加载前注入的宿主接口取用（安装版由全局桥 `moduleBundleInstalled.ts` 挂载），契约变化两边同改。
- 各模块的后端能力（`/api/agent/*`、插件、工作区文件、`/api/workspace/*`、`/api/science/*`、`/api/news/*` 等）常驻客户端 Rust 宿主（`crates/codaRuntime`），不随前端包下载或删除。
- 一级入口依次为 Coda、Work、Harness、Science、News，模块已安装且启用才出现。

## 打包与下载

- 桌面 Coda Bot 正式构建不打包 Work、Harness、Science 三个按需模块包（`CODA_WEB_WORKBENCH`、`CODA_WEB_HARNESS`、`CODA_WEB_SCIENCE` 均为 `installed`），按需从主更新源下载与 Coda 同版本的签名包。News 在 N1 作为桌面内置模块打包，N2 补齐签名包下载。
- 模块包用与 Coda 同一把更新密钥签名，以 `kind`（`"workbench"`、`"harness"`、`"science"`）区分。不得为下载另建信任根或放宽验签。
- 开发模式直接打包。独立桌面 App 按 `CODA_APP_PRODUCT` 内嵌对应模块前端并停用其他模块。
- 浏览器接力入口（`services/relayBrowser/ui`）独立构建，**绝不打包也不提供四个模块包**。接力进入电脑后的模块由电脑提供。

## 模块退出

- Work、Harness、Science 均可在「设置 → 模块」下载、删除与关闭（`settings.{workbench,harness,science}.enabled`，缺省开启）。News 在 N1 只有「设置 → 模块」的开关。其他 Coda 与 Work 能力不受影响。
- 关闭只管界面，隐藏入口。删除只删前端包，保留工程、会话与设置。
- 关闭或删除前先离开该模块的页面，并完成收尾：
  - Work：按工作台离开守卫保存并释放占用。关闭后已下载的工作台仍供 Coda 后台操作，未下载或删除后不提供。
  - Harness：经 `registerHarnessLeaveGuard` 确认暂停进行中的对话后卸下，页面留在后台时也一样。
  - Science：经 `registerScienceLeaveGuard` 保存状态并释放工程租约。关闭界面后，已安装的 `"science"` 折叠工具组仍保留后台数据能力，删除后完全停用。
