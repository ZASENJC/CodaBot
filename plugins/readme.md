# 插件与脚手架

[文档地图](../docs/docMap.md) · [开发白皮书](../docs/developerWhitepaper.md) · [工具与插件规则](../docs/rules/tools.md)

| 入口 | 源码与构建方式 | 宿主读取位置 |
| --- | --- | --- |
| 画布节点 | [节点集合](./nodes/readme.md) · [节点脚手架](./nodeScaffold/readme.md) · `bun run build:nodes` | `build/nodes/` |
| 文件扩展 | [扩展集合](./ext/readme.md) · [扩展脚手架](./extScaffold/readme.md) · `bun run build:ext` | `build/ext/` |
| Agent 团队 | [团队集合](./teams/readme.md) · [团队脚手架](./teamScaffold/readme.md) · `bun run build:teams` | `build/agents/` |
| 内置技能 | [技能集合](./skills/readme.md) | 开发态从 `plugins/skills/` 同步，安装版从 `app/skills/` 同步 |
| 自定义工具 | [v2 工具脚手架](./toolScaffold/readme.md) | 用户安装的 `.tool.js` 由 [QuickJS 宿主](../crates/codaPluginHost/readme.md)运行 |
| MCP 接入配置 | [高德地图](./amapMaps/readme.md) | 由使用者配置外部 MCP 服务 |

## 源码、构建产物与数据目录

[产品构建档](../apps/desktop/shell/scripts/desktopConfig.ts)分别决定 Work 资源和内置技能的装配范围。[打包脚本](../apps/desktop/shell/scripts/stage.ts)负责复制资源，[Rust 宿主](../apps/desktop/shell/src/native.rs)负责应用启动时同步。

| 桌面构建档 | 节点、文件扩展、团队 | 内置技能 |
| --- | --- | --- |
| Coda Bot、独立 Work | 随包提供 | 随包提供 |
| 独立 Harness | 不装配 | 随包提供 |
| 独立 Science | 不装配 | 不装配 |

开发态的脚手架可把资源同步到仓库的 `data/`。桌面开发窗口默认使用 `.tauriDev/`。排查改动未生效时，先核对构建产物、当前构建档和实际数据根，再查[内置资源同步语义](../docs/developerWhitepaper.md#44-错误码版本保护内置管理与脱敏规则)。

在根目录运行 `bun run map --packages plugins` 查工作区包。运行 `bun run dev:plugins` 构建开发版的节点、扩展与团队。开发态资源定位与按产品装配见[桌面外壳](../apps/desktop/shell/readme.md)。

跨节点共享组件在 [nodeShared](../packages/nodeShared/readme.md)，内置原生工具在 [codaRuntime](../crates/codaRuntime/readme.md)。新增或修改插件时，按[白皮书第 4–6 章](../docs/developerWhitepaper.md#4-内置工具与插件扩展清单及运行规范)核对清单，补齐独立子包七章说明和双端宿主登记，同步文档并执行交付验证。
