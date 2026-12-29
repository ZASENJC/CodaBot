# 浏览器接力服务（`@coda/relay-browser`）

[独立服务](../readme.md) · [开发白皮书](../../docs/developerWhitepaper.md)

独立 Bun / Express 进程，通过 `@coda/identity` 接入 OIDC，托管 `build/webWorkbench`。原生 App 直接访问[中继 Worker](../relay/readme.md)。

- [index.ts](src/index.ts) 启动服务，[app.ts](src/app.ts) 挂载页面与 API，[runtime.ts](src/runtime.ts) 核验来源和预期账号。
- [identity.ts](src/identity.ts) 处理登录、刷新、内省与退出。[database.ts](src/database.ts) 在独立数据库中存储密封会话、登录流程、已消费票据及入口设置。
- [relay.ts](src/relay.ts) 查询设备、切换接力、签发进入票据，供 Worker 换取和续签浏览器票据。路由见[生成清单](src/router.ts)。

[独立选机页](./ui/src/app.vue)从 [ui/index.html](./ui/index.html) 启动，按子路径取用[通用按钮和提示](../../packages/ui/readme.md)，经 [webSession.ts](./ui/src/webSession.ts) 登录、切换账号和退出。访客偏好保存在当前浏览器，已登录的设置按身份读写。页面只在可见时刷新设备，进入电脑后由中继转发桌面界面。

仓库根目录分别用 `bun run dev:relayUi` 和 `bun run dev:relayBrowser` 启动页面与服务。`bun run build:relayUi` 输出到 `build/webWorkbench`，`bun run build:relayBrowser` 输出到 `build/relayBrowser`。本目录用 `bun run routes`、`bun run typecheck` 和 `bun run start`。配置见[浏览器接力](../../docs/cloudRuntime.md)，路由见[云端细则](../../docs/rules/cloud.md)。
