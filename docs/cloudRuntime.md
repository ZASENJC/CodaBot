# 浏览器接力

[接力服务](../services/relayBrowser/readme.md) 托管登录和选机页面，用户连接电脑后由[中继 Worker](../services/relay/readme.md) 把请求转发给对应桌面。App 的设备登记、直连和接力独立运行。桌面执行工程操作、工具调用和模型请求，浏览器入口服务仅保存登录状态、票据消费记录和用户设置。

## 开发与构建

- 仓库根目录分别执行 `bun run dev:relayBrowser` 与 `bun run dev:relayUi`，服务端默认监听 3000。开发时 `CODA_CLOUD_ORIGIN` 取 Vite 实际 Origin，两个进程使用相同的 `CODA_SERVER_PORT`。
- `bun run build:relayUi` 生成页面到 `build/webWorkbench`。`bun run build:relayBrowser` 生成服务到 `build/relayBrowser`。配置环境后执行 `bun run --cwd services/relayBrowser start`，访问服务根路径。
- [路由清单](../services/relayBrowser/src/router.ts) 的生成要求见[云端细则](./rules/cloud.md)。

| 配置 | 用途 |
| --- | --- |
| `CODA_CLOUD_ORIGIN` | 浏览器实际使用的完整 Origin。生产使用 HTTPS。OIDC 回调在同源 `/api/cloud/auth/callback` |
| `CODA_SSO_ORIGIN` | 身份服务根地址，中继地址来自其 `GET /api/meta` |
| `CODA_WORKBENCH_CLIENT_SECRET` | SSO 已启用的 `codaWorkbench` 机密客户端凭据 |
| `CODA_CLOUD_SECRET` | 独立的 32 字节十六进制会话存储密钥，同一数据库固定使用 |
| `CODA_RELAY_TICKET_SECRET` | 独立的 32 字节十六进制票据密钥，与 Worker 的 `RELAY_TICKET_SECRET` 配对 |
| `CODA_DATA_DIR` | 数据根目录，默认使用仓库的 `data`。会话库与独占进程锁位于其 `relayBrowser` 子目录。显式配置建议用绝对路径。从 `services/relayBrowser` 启动时，相对值仍按迁移前的 `apps/relay/browser` 解析，其他启动位置按当前工作目录解析 |
| `CODA_SERVER_HOST`、`CODA_SERVER_PORT` | 可选监听地址和端口 |

## 账号与接力

[选机页](../services/relayBrowser/ui/src/app.vue)通过 [webSession.ts](../services/relayBrowser/ui/src/webSession.ts) 在同一浏览器的 Web Locks 内串行切换身份，跨标签页同步修订号。`/api/cloud/auth/*` 处理授权、回调、提交、当前身份和退出。访问令牌和刷新令牌由登录服务保管，网页使用 HttpOnly 会话 Cookie。`/api/settings/{get,save}` 按签发方、租户和用户标识保存入口设置，页面同时携带预期用户和租户。身份校验见[身份细则](./rules/identity.md)。

`/api/relay/devices` 和 `/api/relay/toggle` 经当前账号向中继查询或切换设备。`/api/relay/open` 在设备在线且已开启时签发进入票据。中继的 `WORKBENCH_ORIGIN` 指向本服务，`POST /api/relay/renew` 负责一次性兑换和后续实时核验。进入电脑后，[桌面接力会话](../apps/desktop/ui/src/lib/relaySession.ts)从电脑读取账号，向同源接口携带预期用户。浏览器退出由中继 `/api/cloud/relay/exit` 清除接力 Cookie。票据期限、接力授权与工程边界见[跨端交接](./crossDeviceHandoff.md#4-跨端接力)。

服务使用[独立的 SQLite 库](../services/relayBrowser/src/database.ts)，首次使用需要重新登录。接力库从版本 1 升至版本 2 时，原设置缺少租户信息，服务将其保留在 `unscopedSettings` 表，新设置按完整身份单独保存。旧聊天、任务、素材库和对象存储均与接力库隔离。[B 站音源](./mediaCompatibilityLayer.md#b-站音源)由客户端媒体插件处理。
