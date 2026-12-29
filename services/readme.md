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

| Worker | 构建根目录 | 监听路径 | 构建输入 |
| --- | --- | --- | --- |
| [接力中继](./relay/readme.md) | `services/relay` | `services/relay/**` | 独立的 Worker 源码与 Durable Object 绑定 |
| [官网](../apps/site/readme.md) | 仓库根目录 | `apps/site/**`、`packages/tokens/**` | 根目录锁定安装依赖后执行 `bun run --cwd apps/site build` |
| [匿名统计](./telemetry/readme.md) | `services/telemetry` | `services/telemetry/**` | D1 与统计迁移 |
| [资讯](./news/readme.md) | `services/news` | `services/news/**` | D1、Workflows 与定时任务 |
| [问题反馈](./feedback/readme.md) | `services/feedback` | `services/feedback/**` | D1 与反馈迁移 |

统计、资讯和反馈的公开配置用全零 `database_id` 占位。构建环境从加密变量 `D1_DATABASE_ID` 生成临时 `wrangler.deploy.jsonc`。迁移和发布使用同一份配置，迁移成功后才能发布。维护权限见[生产服务边界](../AGENTS.md#生产部署)。用户自建空间使用[独立模板](./workspace/readme.md)。
