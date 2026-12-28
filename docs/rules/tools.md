# 工具、插件与 MCP

[返回仓库总纲](../../AGENTS.md) · 本页是总纲的强制细则，路径以仓库根为准。工具宿主、插件格式与风险分级的实现见[开发白皮书](../developerWhitepaper.md)、[Runtime 说明](../../crates/codaRuntime/readme.md)与[原生工具设计](../nativeToolsAndRustBuildDesign.md)。

## 内置工具与插件

- 客户端内置工具统一由 `crates/codaRuntime`（`codaRuntime::builtinTools`）原生实现，并管理启停（`.disabled`）、卸载（`.removed`）、配置（`<data>/toolData/<id>/config.json`）与系统钥匙串凭据。禁止新增 TS 内置工具包。
- 内置工具的对话卡片与设置面板放 `apps/desktop/web/src/components/builtinTools/`，经动态 `import()` 按需懒加载。画布共享类型与 Schema 收口至 `@coda/contracts`。
- 工作区文件工具的标识为 `"files"`，`"workspace"` 归 Coda for Work 协作空间工具组。
- 用户导入或经 `pluginBuilder` 构建的自定义、第三方工具插件，统一用 v2 单文件 ESM 格式（`<data>/toolsV2/<name>.tool.js`），在 `crates/codaPluginHost` 的 QuickJS 中经 `@coda/host` C1 门禁运行。v1 工具插件已全面移除。
- 节点、扩展、团队专属的组件、提示词、预设和业务逻辑放在所属插件包内。跨节点共享的放 `packages/nodeShared`（`@coda/node-shared`），`packages/nodeScaffold` 只放通用节点能力、构建配置和宿主接口。三者仍按 v1 清单契约运行。

## 工具化与 MCP

### 一份实现，多处对接

- 内置工具、自定义插件与业务模块对外提供的能力，一律用统一工具声明（`name`、`description`、JSON Schema 参数、取消感知执行器），每项能力只有一份实现。内置工具在 `crates/codaRuntime` 原生实现，自定义 v2 插件经 `ToolPluginV2.createTools` 声明。
- Coda、Work 的内置 Agent、本机内核会话的工具包与对外 MCP，都由宿主从同一份工具注册（`crates/codaRuntime/src/registry/tools.rs` 与 `ToolCatalog`）对接。不另写 MCP 专用或 Coda 专用实现，也不在 Skill 或提示词里复制工具逻辑。
- 新增或改动的能力必须同时能在 Coda 对话中调用、经对外 MCP 暴露，否则视为未完成。例外只有下一节所列。

### 例外

- **例外①**：Harness 远程 VPS 工具组 `harnessRemote`。全局 MCP 令牌的会话看不到，对外只经作用域授权开放，范围与只给真人的操作见 [Harness 规则](./harness.md#远程工具组-harnessremote)。
- **例外②**：会话内控制与编排原语，即由宿主注入、离开当前对话回合就没有意义的工具（如 `todoPlan`、`subAgent` / `report`、`updateGoal`、权限连接器的会话内授予 `permissionConnector`）。只在 Coda 对话与内置 Agent 回合内开放，不经对外 MCP 暴露，但仍须在 `reviewToolCall()` 登记风险类别。Harness 的[会话互通](./harness.md#会话互通)与[会话工作流](./harness.md#会话工作流)也属此类，它们只随本机内核会话注入、不进 Coda 对话，由自己的执行器询问主人，不经 `reviewToolCall()`。
- Bot 单聊本地内核的回忆接口与主人专属切换操作，按[单聊本地内核](./bot.md#单聊本地内核)隔离。
- 纯人机或系统设施（远程桌面、设备接力、账号与设置管理等）不是模型工具，不适用本节。以后要做成 Agent 可调用工具（如远程桌面 RD5），须像 `harnessRemote` 一样先在这里单独登记。

### 调用路径

| 调用方 | 怎么连到宿主的工具 |
| --- | --- |
| 内置内核 | 进程内直接调用 |
| Bot 单聊的本机 Codex、agy | 经[回合授权](../botLocalKernelsDesign.md#模块调用)，约束见[单聊本地内核](./bot.md#单聊本地内核) |
| Harness 与 Science 的本机内核会话 | 经随会话授权的工具包，约束见[外部内核规则](./harness.md#专用内核共同遵守) |
| 对外 MCP 客户端 | 宿主（`crates/codaRuntime/src/mcpServer` 与 `desktop/mcpSource.rs` 的 `NativeMcpSource`）从同一份注册包装，遵守现有开关、Bearer 凭证、Host / Origin 与工作区边界 |

用户接入的外部 MCP 服务由宿主作为客户端接入（`crates/codaRuntime/src/mcpClient` 的 `McpClients`），Coda 与 Work 共用。

### 各类模块的接法

- 节点能力经 `workbench` / `nodeTools` 调用，不为每种节点单建工具。团队经 `runTeam`。
- 音乐、语音转写、FFmpeg、媒体生成、联网搜索、受控浏览器、社交与邮箱连接器、Work 协作空间等客户端内置能力，统一在 `crates/codaRuntime` 的原生工具层实现，支持按工具启停与配置。
- 用户自建的扩展能力做成 v2 `.tool.js` 插件。
- `appOperations` 对 Coda 只开放给主人。
- 纯界面扩展（`packages/ext`）不要求工具化。`apps/lite` 是有信任边界的云端服务端，不纳入。

### 协作空间工具包

- `"workspace"` 工具组的唯一目录在 `crates/codaWork/src/toolCatalog.rs`，经三个出口同构暴露，并附 `coda://workspace/ops-kb-skill` 资源：Coda 回合、本机 `/mcp`（含 `coda_wst_` 作用域授权与 ACP 注入）、远端 `apps/workspace` 的 `/mcp`。
- 任何协作空间功能、`/api/workspace/*` 路由或字段变更，必须在同一改动内同步[工具包设计第 8 节](../workWorkspaceToolkitDesign.md#8-全仓登记清单与防漂移wt-d10)列出的全部登记点，提交前跑 `bun run --cwd packages/contracts validate:inventory`。
- 只给真人的操作登记为 `HumanOnly` 并写明理由，绝不做成工具。
- 公网暴露、破坏性操作与本机文件上传一律由执行器强制主人授权卡，外部来源的卡只在 Coda 桌面弹。

### 权限登记

- 新工具必须在 `packages/bot` 的 `reviewToolCall()` 中登记风险类别：只读、改工作区、改全局、消耗算力、对外发送或上传、删除覆盖。
- 未登记的工具、外部 MCP 工具与 `appOperations` 写操作默认需要主人授权。
- 硬性禁止的操作在任何模式下都不放行，宿主、插件与外部 MCP 都不能放宽。
- 工具返回中的密钥等敏感字段统一脱敏。

### Skill 只写流程

- Skill 只描述多步编排、先后顺序与领域规范（如工作台、分集流程），不承担能力，也不能代替工具。
- 给外部 Agent 的说明经 MCP resources（`crates/codaRuntime/src/routes/mcp/skill.md`）提供。
