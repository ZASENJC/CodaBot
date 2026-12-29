# 独立服务（`services`）

[文档地图](../docs/docMap.md) · [开发白皮书](../docs/developerWhitepaper.md)

各服务按独立运行或部署单元组织。[应用与服务](../docs/rules/products.md#应用与服务)规定源码边界，公共接口见[共享契约](../packages/contracts/readme.md)，浏览器接力复用[服务端工具](../packages/serverKit/readme.md)。变更前按[文档地图](../docs/docMap.md)查阅对应服务说明。

| 目录 | 定位 | 运行时与职责 | 说明文档 |
| --- | --- | --- | --- |
| `relayBrowser/` | 浏览器接力服务 | OIDC 登录、用户设置、电脑选择、票据签发与续签，独立构建和托管选机页 | [relayBrowser/readme.md](./relayBrowser/readme.md) |
| `relay/` | 跨端接力中继 | Cloudflare Worker + Durable Object（仅依赖 SSO 验签，不保存工程副本） | [relay/readme.md](./relay/readme.md) |
| `workspace/` | 用户自建协作空间 | 独立 Worker，支持 D1 和可选 R2，由 [codaWork](../crates/codaWork/build.rs) 从源码打包进客户端 | [workspace/readme.md](./workspace/readme.md) |
| `feedback/` | 问题反馈收集 | Cloudflare Worker + D1（含读副本与容错定时同步），脱敏摘要由 `codabot-app` 同步公开仓库 Issue，附图与日志留存私有 D1 | [feedback/readme.md](./feedback/readme.md) |
| `telemetry/` | 匿名使用统计 | Cloudflare Worker + D1（覆盖索引、读副本与每小时预汇总快照，可在隐私设置中关闭） | [telemetry/readme.md](./telemetry/readme.md) |
| `news/` | 科技/AI 资讯聚合 | Cloudflare Worker + APAC D1（读副本）+ Workflows + Cron（零 `@coda/*` 依赖，公开只读早晚报/快讯与合规 X 入库，支持离线确定性回退） | [news/readme.md](./news/readme.md) |

含 `package.json` 的服务加入根工作区。根目录运行 `bun run typecheck` 检查这些服务，纯 Worker 中继的类型生成和检查见[中继说明](./relay/readme.md)。运行浏览器接力见[登录服务](./relayBrowser/readme.md)。

从旧检出切换时，先停止本地 Worker。要沿用本地配置和数据库，将 `apps/` 下对应服务的 `.dev.vars`、环境专用文件和 `.wrangler/` 备份后迁到 `services/` 下的同名目录。目标已有数据时先核对来源，避免覆盖。浏览器接力的会话路径见[数据目录配置](../docs/cloudRuntime.md)。

## 边缘 Cloudflare Worker 统一约定

- **生产安全与观测基线**：线上常驻 Worker（`coda-site`、`coda-relay`、`coda-news`、`coda-telemetry`、`coda-feedback`）统一在 `wrangler.jsonc` 关闭 `workers_dev` 与 `preview_urls`（仅经自定义域名提供服务），开启 `observability`（Logs 与 Traces，全量采样），并显式设置 `limits.cpu_ms`（API / 官网 / 接力 `10000`，含 Cron 批处理的统计 / 资讯 / 反馈 `30000`）。
- **Workers Builds（Monorepo）接入配置**：五个常驻 Worker 的构建配置要求跟踪公开仓 `ZASENJC/codabot` 的 `main` 分支，不自动部署 `dev`，统一关闭 Preview URLs。
  - `services/relay`（`coda-relay`）：零外部依赖且无 D1 占位符；Root Directory `/services/relay`、Watch Paths `services/relay/**`、部署命令 `npx wrangler@4 deploy`。
  - `apps/site`（`coda-site`）：依赖工作区包 `@coda/tokens`；Root Directory `/`、Watch Paths `apps/site/**` 与 `packages/tokens/**`、构建命令 `bun install --frozen-lockfile && bun run --cwd apps/site build`、部署命令 `bunx wrangler@4 deploy --cwd apps/site`。
  - `services/telemetry`、`services/news`、`services/feedback` 各自以所在目录为构建根，分别监听 `services/telemetry/**`、`services/news/**` 和 `services/feedback/**`。公开仓的 `wrangler.jsonc` 保留全零 `database_id` 占位。构建容器在对应 Worker 目录用加密环境变量 `D1_DATABASE_ID` 替换占位，生成仅供本次构建使用的 `wrangler.deploy.jsonc`。迁移和部署显式使用同一份临时配置，仅在迁移成功后部署。

    ```sh
    wrangler d1 migrations apply DB --remote --config wrangler.deploy.jsonc &&
      wrangler deploy --config wrangler.deploy.jsonc
    ```
