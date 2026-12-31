# 共享契约

[iCloud 同步](./src/clientPolicy.ts)经 `LifeCommand` 和 `LifeResult` 传递开关、范围、预览凭据和冲突页，本机清理范围见 `ClientClearScope`。

[消费回顾](../../docs/lifeAssistantDesign.md#第五阶段回顾与检索)用 `LifeReport` 与 `LifeBucket`，iOS 小组件消费 `LifeOverview`。

[日常记录](../../docs/lifeAssistantDesign.md#第四阶段日常管理)使用整数微度 WGS84 坐标和以米计的精度。扫描页经 `LifeCommand.pages` 传入。

生活直连的设备、核对状态、待同步标记、上次同步时间和冲突数使用 `LifePeer`，绑定时要在手机上确认的校验码由 `RelayPair.compare` 标出。见[可信同步与稍后处理](../../docs/lifeAssistantDesign.md#第三阶段可信同步与稍后处理)。

生活收纳的 `LifeUpload` 传输文件名与内容，`LifeAsset` 保存记录的附件元数据。见[快捷录入](../../docs/lifeAssistantDesign.md#第二阶段快捷录入与收纳)。

[智能记账](../../docs/lifeAssistantDesign.md#截图识别与自动记账)的 `LifeCommand.receipt` 携带图片 SHA-256 摘要和 `LifeReceiptLine` 列表。左上角为原点，坐标、宽高和各候选置信度均用万分比整数。`LifeReceiptSettings` 在命令和结果间传递自动记账、通知隐藏金额和保留原图选项。`LifeCommand.pending` 用于筛选待确认交易。

[生活助手](../../docs/lifeAssistantDesign.md)的本机 `life` 通道使用 [clientPolicy](./src/clientPolicy.ts) 的 `LifeEntry`、`LifeCommand` 和 `LifeResult`。

[分类与生活偏好](../../docs/lifeAssistantDesign.md#二级分类与生活记忆)沿用该通道。`LifeEntry.category` 保存一级名，`subcategory` 保存二级名，`categoryId` 引用所选最深一级。对外转账用 `direction` 区分 `income` 和 `expense`，`pending` 标记仍待确认的交易。单笔保存的 `confirmed` 表示本人已核对，`remember` 表示同时固定规则。页面批量收纳的 `confirmedRows` 只包含本人逐笔核对过的行号，首行为 0。`categoryOptions` 只返回分类字典，`categories` 另含建议。

本人页面用 `list` 的 `transferFor` 查询可核对的另一侧流水。用 `save` 和 `confirmed` 提交转出账及 `LifeEntry.transferPeer`，两侧原账由宿主核对。

- `categories` 返回 `LifeCategory` 和 `LifeCategorySuggestion`。`saveCategory`、`mergeCategory`、`ignoreCategory` 使用 `categoryChange`。新建可传原建议用途 `purpose`，合并传建议名及目标二级 `id`。
- `previewCategory` 使用目标二级 `id` 和用途，可指定 `start`（含）与 `end`（不含）。`categoryPreview` 给出本批首末交易时刻、笔数、合计分和 `token`。`backfillCategory` 重传相同条件并用 `text` 传递该值。撤销沿用 `undoId`。
- `preferences` 按 `domain` 分页，传 `LifePreference` 可精确匹配 `subject` 和 `scene`。商户用 `ledger`，对外转账用 `transfer`，另支持 `reminder`、`shopping`、`belonging`。`savePreference` 固定或按原标识修改规则，本机页面通过 `previewClearPreferences` 预览后携带票据与本人确认，用 `forgetPreference` 遗忘指定偏好，或 `clearPreferences` 按领域清理。`setLearning` 按领域传 `enabled`，查询返回 `learningEnabled`。

[子钱包](../../docs/lifeAssistantDesign.md#主钱包与子钱包)用 `LifeWallet` 表示规则及历史范围，`LifeWalletGroup` 组合 `LifeWalletCondition`。在 `walletPreview` 之后，`walletSave` 或 `walletRebuild` 回传预览的 `wallets[0]` 和 `walletToken`。`walletView` 按 `walletIds` 合并，留空查看主钱包，`walletSummary` 补充净额和实际日期范围。`walletMatch` 返回单笔匹配原因，`walletChoose` 和单笔 `save` 接收 `walletChoices`，每项携带钱包修订。`LifeEntry.refundOf` 引用原支出的主账标识。

[权限管理](../../docs/permissionCenterDesign.md)的本机读写入口登记在 C4。原生权限目录、对话工具选择、角色覆盖和记录来自 `clientPolicy.ts`。

Harness 本机 Claude Code 使用供应商 `claude`，与远程 `claudeCode` 分开。见[本机 Claude Code](../../docs/harnessAcpDesign.md#本机-claude-code)。

`@coda/contracts` 提供前后端共用的类型、工程清单解析和相关数据处理工具。

## 公开入口

本机通道 `botClearLocalHistory` 使用 `ClientClearRequest`、`ClientClearScope`、`ClientClearResult`。iOS 先发送 `preview`，再按 `confirm`、`commit`、`queue`、`finish` 逐步交回上一步签发的一次性票据。`cancel` 放弃授权，`status` 查询本机进度。范围中缺失的可选数量表示未知，记录与附件分别核对。见[清理范围](../../docs/lifeAssistantDesign.md#数据生命周期与本机清理)。

`ClientKernelQuery`、`ClientKernelModel` 与 `ClientKernelCatalog` 对应 [Bot 原生模型](../../docs/botLocalKernelsDesign.md#原生模型与对话)的桌面本机和可信设备入口。回合事件复用同一目录。

[设置保存](./frontendApi.json)与按会话保存内核（桌面 `botKernelSave`、受信设备 `botRelayKernel`）登记运行中切换内核的占用响应。受信设备的 `botRelayList` 返回带内核与修订的会话列表，[接力会话一览](../../docs/botRelaySessionsDesign.md)用它合并本机与远端会话。`ClientKernelAccess` 对应[桌面分享授权](../../docs/botLocalKernelsDesign.md#查看和撤回分享授权)。`ClientLoginProgress` 供两端展示[登录进度](../../docs/botContinuity.md#登录处理)。主工作机的工作台领取和回执使用桌面入口。本机管理和受信设备入口从 C4 清单生成，变更、待同步角色和[缺失附件数量](../../docs/botContinuity.md#存量对话与附件)由 `ClientBotSync` 传递，消息删除、角色移除与保留预览共用 Bot 通道入口，`ClientBotRevision` 逐个绑定删除预览与会话文件，调用位置见[对话同步](../../docs/botContinuity.md)。

| 入口 | 源码 | 职责 |
| --- | --- | --- |
| `@coda/contracts/hostApi` | [src/hostApi.ts](./src/hostApi.ts) | C1 插件宿主能力门禁契约与参数校验 |
| `@coda/contracts/ai` | [src/ai.ts](./src/ai.ts) | 模型、消息与上下文通用校验类型 |
| `@coda/contracts/kernelEvent` | [src/kernelEvent.ts](./src/kernelEvent.ts) | C3 v2 内核命令、事件与正文安全处理工具 |
| `@coda/contracts/sessionFile` | [src/sessionFile.ts](./src/sessionFile.ts) | C3 v2 JSONL 会话头与条目 Schema |
| `@coda/contracts/apiInventory` | [src/apiInventory.ts](./src/apiInventory.ts) | C4 前后端路由清单 `frontendApi.json` 校验 Schema |
| `@coda/contracts/agent/types` | [src/agent/types.ts](./src/agent/types.ts) | Agent 事件、Bot 原生模型菜单与输入能力、引用、上下文、子 Agent 与宿主会话输入动作类型 |
| `@coda/contracts/agent/mentionSources` | [src/agent/mentionSources.ts](./src/agent/mentionSources.ts) | 画布节点输出引用的数据类型、查询和构造（不再有全局素材引用），以及按文件名判断媒体类型的 `mentionAssetType` |
| `@coda/contracts/singleAgent/types` | [src/singleAgent/types.ts](./src/singleAgent/types.ts) | 单 Agent 工具、结果、状态和事件类型 |
| `@coda/contracts/desktop` | [src/desktop.ts](./src/desktop.ts) | 桌面运行时、协议请求、更新信息以及工作台 / Harness / Science / News 模块签名包契约类型 |
| `@coda/contracts/productModules` | [src/productModules.ts](./src/productModules.ts) | 产品系列 ID、模块注册表（`Work`、`Harness`、`Science`、`News`）、固定一级入口顺序与包/设置键元数据 |
| `@coda/contracts/clientPolicy` | [src/clientPolicy.ts](./src/clientPolicy.ts) | 多端共用数据类型与可信接力操作权限分级 |
| `@coda/contracts/clientApi` | [src/clientApi.ts](./src/clientApi.ts) | 从 C4 的 client 登记生成的接口清单，和 Swift、Rust 一同输出 |
| `@coda/contracts/browserRelay` | [src/browserRelay.ts](./src/browserRelay.ts) | 浏览器接力设备列表与切换回执共用的设备信息类型和校验。 |
| `@coda/contracts/harnessRelay` | [src/harnessRelay.ts](./src/harnessRelay.ts) | 可信设备申请、批准、撤销与会话收回的管理视图及接力事件。仅限原生设备，详见[立项设计](../../docs/iosNativeDesign.md) |
| `@coda/contracts/harnessAcp` | [src/harnessAcp.ts](./src/harnessAcp.ts) | 本机外部内核（`/api/harness/acp/*`，专用供应商含 [Grok Build](../../docs/harnessAcpDesign.md#grok-build)，由 `grokCodaModels` 声明新建时可选 `codaModels`，桌面 Harness 另有 `ext-local-*` / `ext-acp-*` 登记项，请求带查询参数 `vendor`，含 `dsh` 与 Codex 共用的内核操作 `KernelAction`、目标 / 任务 / 重试事件、计划与提示片段、Codex 写入占用标记 `codexWriterBusy`、桌面权限范围 `forNewSessions`、工作流子会话标记 `step` 与 Harness 内核标识）前后端共用契约，模型、思考强度与模型桥状态的类型也供 Science 单聊使用 |
| `@coda/contracts/acpModels` | [src/acpModels.ts](./src/acpModels.ts) | 外部内核模型列表的纯函数：按来源分区、判断分区和所选模型能不能用、找出模型与思考强度选项、把记住的选择对回现在的条目，Harness 与 Science 共用 |
| `@coda/contracts/harnessKernels` | [src/harnessKernels.ts](./src/harnessKernels.ts) | 本机内核管理（`/api/harness/kernels*`）前后端共用契约、通用 ACP 登记与候选、专用内核名称 `kernelLabels` 与显示、默认、上次使用的偏好 `HarnessKernelPrefs` |
| `@coda/contracts/harnessRemote` | [src/harnessRemote.ts](./src/harnessRemote.ts) | Coda Harness 远程 VPS（`/api/harness/remote/*`）前后端共用契约，含远程工具包外部授权卡（`toolkit.approval` / `toolkit.approvalResolved` 事件、`/toolkit/approvals`）与对外 MCP 授权（`/toolkit/grants`），会话来往与工作流的变化也经它的事件流通知（`sessions.changed`） |
| `@coda/contracts/harnessSessions` | [src/harnessSessions.ts](./src/harnessSessions.ts) | Harness 会话互通（`/api/harness/sessions/*`，工具包 `coda-sessions`）前后端共用契约：来往的双方、消息与状态，工作流与它的步骤 |
| `@coda/contracts/news` | [src/news.ts](./src/news.ts) | Coda News（`/api/news/*`）前后端共用契约：频道/早晚报/快讯条目/正文清洗/三口吻流式锐评/OPML 与 4 源 Agent 脉搏快照 |
| `@coda/contracts/projectManifest` | [src/projectManifest.ts](./src/projectManifest.ts) | 工程清单类型、严格解析和素材路径生成 |
| `@coda/contracts/nodeMenu` | [src/nodeMenu.ts](./src/nodeMenu.ts) | 节点菜单的归一化、解析、过滤和序列化 |
| `@coda/contracts/modelReasoning` | [src/modelReasoning.ts](./src/modelReasoning.ts) | 模型思考等级、类型与中文档位名 `thinkingLevelLabels` |
| `@coda/contracts/modelData` | [src/modelData.ts](./src/modelData.ts) | 内置聊天模型元数据表 `modelGroups`（真相源位于 [data/models.json](./data/models.json)，TS 与 `crates/codaRuntime/build.rs` 双端共读） |
| `@coda/contracts/customModel` | [src/customModel.ts](./src/customModel.ts) | 模型条目编号的生成与拆解：自定义供应商前缀、网关的分组后缀、旧版 UUID 后缀，以及目录里查不到名称时的写法 |
| `@coda/contracts/modelCatalog` | [src/modelCatalog.ts](./src/modelCatalog.ts) | 模型目录的分组、命名、旧编号对回条目与倍率文字，所有选择模型的地方共用，规则见[设计规范](../../docs/designSystem.md#1114-模型选择d75) |
| `@coda/contracts/documentFormats` | [src/documentFormats.ts](./src/documentFormats.ts) | 文档和文本格式、MIME 类型识别与文本解码 |
| `@coda/contracts/agent/toolCalls` | [src/agent/toolCalls.ts](./src/agent/toolCalls.ts) | 工作台调用、提问卡片、工具调用状态与工具执行结果的共享类型 |
| `@coda/contracts/canvas` | [src/canvas.ts](./src/canvas.ts) | 工作台画布上下文、节点工具接口与画布操作 Zod Schema（`canvasSchemas`、`canvasOperations`） |
| `@coda/contracts/canvasShortcuts` | [src/canvasShortcuts.ts](./src/canvasShortcuts.ts) | 画布快捷键默认值、字段清单、规范化与按键匹配纯函数 |
| `@coda/contracts/appShortcuts` | [src/appShortcuts.ts](./src/appShortcuts.ts) | 应用快捷键目录（通用与各模块命令、[Bot 对话内查找](../../docs/botMode.md#对话内查找)和默认键位）、系统保留键、绑定校验、冲突判断与按键识别纯函数；应用级快捷键的唯一清单（Work 画布内的键位另见 `canvasShortcuts`） |
| `@coda/contracts/workspace` | [src/workspace.ts](./src/workspace.ts) | Coda for Work 协作空间前后端、Worker 与工作台共享类型契约 |
| `@coda/contracts/pluginManifest` | [src/pluginManifest.ts](./src/pluginManifest.ts) | 四类插件共用的清单字段规则、长度上限、严格 SemVer 比较与文件头解析 |
| `@coda/contracts/settingsSave` | [src/settingsSave.ts](./src/settingsSave.ts) | `PUT /api/settings/save` 的请求结构（Zod）；`exportContracts` 另导出 input JSON Schema [`settingsSaveInput.json`](./settingsSaveInput.json) 供桌面 Rust 宿主先行校验，不可导出的检查见 [`scripts/settingsSchema.ts`](./scripts/settingsSchema.ts) |

[B 站来源接口](../../crates/codaRuntime/src/routes/music/mod.rs)沿用现有音乐路由。`frontendApi.json` 登记了格式、超时和提取期间的租约冲突。

## 职责与边界

- C1–C4 跨语言契约入口：`./hostApi`（C1，面向自定义 v2 工具插件）、`./pluginManifest`（C2 v2 与 v1 清单校验）、`./kernelEvent` 与 `./sessionFile`（C3 v2）、`./apiInventory`（C4，校验脚本 [`scripts/validateApiInventory.ts`](./scripts/validateApiInventory.ts)）、`./canvas`（画布上下文与操作 Schema）。修改契约后须按[白皮书第 3.4 节](../../docs/developerWhitepaper.md#34-重新生成跨端契约类型与校验要求)重新导出，跨端生成物位置与适用范围见该节。
- C3 v2 的 `./kernelEvent` 提供严格 schema、`prepareKernelWriteText` 与 `prepareKernelToolResult`；后两者只供新正文的可信生产端，不可用于读取或迁移。`./sessionFile` 严格验证 v2，旧文件先识别版本。详见[写入边界](../agentKernel/readme.md)。
- 运行时只依赖 `@coda/identity` 与 Zod，不依赖 `@coda/tools-scaffold` 或任何插件实现包；四个插件脚手架和 [`@coda/server-kit`](../serverKit) 反向依赖本包。
- [桌面外壳](../../apps/desktop/shell)、[桌面前端](../../apps/desktop/ui)、[`@coda/bot`](../bot)、[`@coda/host`](../host)、[`@coda/agent-kernel`](../agentKernel)、Work / Harness / Science / News 模块包（[`@coda/workbench`](../../modules/workbench)、[`@coda/harness`](../../modules/harness)、[`@coda/science`](../../modules/science)、[`@coda/news`](../../modules/news)）、[`@coda/server-kit`](../serverKit)、四个插件脚手架和 [`@coda/model-icons`](../modelIcons) 使用这些公开子路径。
- 工程清单入口只定义结构、解析和路径规则；清单文件的读写由宿主负责。清单中的站点和用户标识只用于提示，不是授权依据。
- 本包不提供 Agent 运行时或桌面宿主的具体实现；宿主按契约装配相应能力。

## 常用命令

在本包目录执行：

| 命令 | 用途 |
| --- | --- |
| `bun run typecheck` | 执行本包 TypeScript 类型检查。 |
| `bun run validate:inventory` | 用 `apiInventorySchema` 校验 `frontendApi.json`、Rust 路由、Swift 与 TypeScript 入口和原生像素帧是否同步，并交叉核对协作空间工具目录 `crates/codaWork/src/toolCatalog.rs` 与路由归类等登记点，防止漂移。 |

## 相关规范

- [仓库模块边界](../../AGENTS.md#模块边界)
- [开发者规则与架构白皮书](../../docs/developerWhitepaper.md)
- [跨端接力：工程清单与素材路径](../../docs/crossDeviceHandoff.md#2-严格工程清单与素材路径)
