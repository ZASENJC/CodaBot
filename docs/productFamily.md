# Coda 产品系列与模块架构

> 第 1–6 节说明现行产品与代码归属。第 7 节汇总进度和验收边界，具体范围见各设计的状态行。规则以[总纲](../AGENTS.md)和[产品细则](./rules/products.md)为准，发现与源码不一致时按实际实现更正。

## 1. 产品系列

Coda 是一个产品系列，以 **Coda Bot** 为主体，连接系列内的所有产品。

- **Coda Harness**、**Coda for Work**、**Coda for Science** 都有两种安装形态：独立桌面 App，或作为模块包装进 Coda Bot（D8）。
- **codacli** 是 Bot、Work、团队、News 与手机本机对话共用的 Agent 内核（D12）。桌面及主工作机可信接力的 Bot 单聊还可选用 Codex 或 agy，适用范围见[内核规则](./rules/products.md#内核)。
- Harness 与 Science 单聊不用 codacli，由用户选定一个外部内核（[设计](./externalKernelDesign.md)）。
- 客户端的后端与内核尽量用原生 Rust 实现（D13，见 3.3）。

| 产品 | 产品 ID | 定位 | 平台与形态 | 关闭／删除 |
| --- | --- | --- | --- | --- |
| **Coda Bot**（codabot） | `bot` | 主体：全平台个人 Agent（Coda 对话）、账号、设置、插件、记忆、设备互联与接力、模块管理；连接系列内的所有产品 | 桌面与移动端；宿主本身 | 不能关闭或删除 |
| **Coda Harness** | `harness` | 面向专业开发者的编程 Agent，界面与易用性同时照顾 vibe coding 用户；只用用户选定的外部内核，旧 DSH 兼容层不恢复（D11） | 仅桌面：Coda Bot 模块、独立 App | 作为模块可关可删 |
| **Coda for Work** | `work` | 工作台画布、工作管理与 workspace，面向专业用户与协作任务用户；协作先限定为单人跨设备（D10） | 仅桌面：Coda Bot 模块、独立 App | 作为模块可关可删 |
| **Coda for Science** | `science` | 论文工作区、文献检索与多模型研讨 | 桌面模块、独立应用构建档 | 作为模块可关可删 |
| **Coda News** | `news` | 科技资讯、早晚报与会话进度提醒 | 桌面 Coda Bot 内置，iOS 接力阅读 | 可关闭，签名包下载和删除待实现 |

表中的平台指模块安装与执行位置。[原生 iOS](./iosNativeDesign.md) 有独立的 UIKit 操作页，可连接电脑使用 Work 协作空间、Harness、Science 和 News。

接力中继、浏览器接力服务、官网、统计、反馈与资讯聚合等服务端（`services/relay`、`services/relayBrowser`、`apps/site`、`services/telemetry`、`services/feedback`、`services/news`）服务整个系列，不属于任何一个产品。`AGENTS.md` 按部署单元划分，本文按客户端产品划分，两者互不替代。

## 2. 总体结构

```mermaid
flowchart TB
  subgraph shared["共用 Rust 核心"]
    codaCore["codaCore<br/>网关 · 数据目录 · 钥匙串与账号 · 更新验签 · lease · 接力"]
    runtime["codaRuntime<br/>回合 · 工具注册与审查 · MCP · 工作区文件"]
    kernel["codaKernel<br/>链接 codacli 内核"]
    pluginHost["codaPluginHost<br/>QuickJS：packages/bot 与插件"]
  end
  subgraph backends["产品后端（Rust）"]
    workBackend["Work"]
    harnessBackend["Harness"]
    scienceBackend["Science"]
    newsBackend["News"]
    localKernel["codaLocalKernel<br/>外部内核与模型桥适配"]
  end
  ios["原生 iOS / iPadOS<br/>Swift · UIKit · coda-ios"]
  bot["桌面 Coda Bot<br/>Coda · Work · Harness · Science · News<br/>三个按需模块与内置 News"]
  appHarness["Coda Harness App"]
  appWork["Coda for Work App"]
  appScience["Coda for Science App"]

  ios -->|本机 Bot| runtime
  ios -->|电脑会话与模块接力| bot
  bot --> shared
  bot --> backends
  appHarness --> shared
  appHarness --> harnessBackend
  appWork --> shared
  appWork --> workBackend
  appScience --> shared
  appScience --> scienceBackend
  harnessBackend --> localKernel
  scienceBackend --> localKernel
  bot -->|单聊可选| localKernel

  classDef base fill:#EFF6FF,stroke:#3B82F6,color:#1E3A8A
  classDef module fill:#F0FDFA,stroke:#14B8A6,color:#134E4A
  classDef core fill:#F5F3FF,stroke:#8B5CF6,color:#4C1D95
  class bot base
  class appHarness,appWork,appScience,workBackend,harnessBackend,scienceBackend,newsBackend,localKernel module
  class codaCore,runtime,kernel,pluginHost core
```

桌面组合根按 [Cargo 特性](../apps/desktop/shell/Cargo.toml)选择后端，按[产品构建档](../apps/desktop/shell/scripts/desktopConfig.ts)装配界面。图中连线表示能力归属。独立应用的构建、安装和发布状态见第 7 节。

## 3. 模块与独立 App 规则

### 3.1 模块（装进 Coda Bot）

本节的“模块”指装进 Coda Bot 的 Work、Harness、Science 与 News（其中 News 在 N1 阶段作为 Coda Bot 桌面内置模块提供，N2 补齐按需下载签名包与删除）。

1. **后端常驻、前端下载。** 模块的后端能力一律链接进 Coda Bot 宿主并常驻，Coda 与对外 MCP 同样在用，不随模块删除。可下载、可删除的只有前端签名包。没有外部模块进程（D11）。
2. **一级入口。** 一级入口由 Coda 加上已安装且启用的模块组成，顺序固定为 Coda → Work → Harness → Science → News（`packages/contracts/src/productModules.ts` 的 `productModuleOrder` 为 `["work", "harness", "science", "news"]`）。模块不可用时，它的入口和路由都不出现，路由守卫回到 `/coda`。各端的入口：
   - 原生 iOS 启动显示 Coda 和模块收纳入口，按需固定其余模块，Coda 可在手机上独立运行，四个模块经接力使用电脑已安装启用的能力，Work 仅开放协作空间。见[原生 iOS 设计](./iosNativeDesign.md)。
   - [浏览器接力入口](./cloudRuntime.md)负责登录与选机，进入电脑后由电脑提供桌面页面与模块（D7、D10，见 7.7）。
   - 接力页面按桌面的 `hostCapabilities` 决定。
3. **关闭与删除。** 统一沿用 Work 已实现的做法（见 [`modules/workbench/readme.md`](../modules/workbench/readme.md)“签名包、下载与删除”“开关与现状”）：
   - **关闭**只管界面：隐藏入口，已下载的部分仍可被 Coda 在后台使用。关闭前，按该模块的离开守卫保存并释放占用。
   - **删除**会删掉前端包，留下 `removed` 标记，之后不再自动下载；工程、会话、设置与模块数据保留。删除后，依赖该模块的 Coda 工具与 MCP 工具停用，提示词也不再提及。
   - 每个模块有两个门控状态：已安装（服务端 `isXInstalled()`、前端 `xInstalled`），以及可用（已安装且开关开启：`isXAvailable()`、`xAvailable`）。
4. **单一信任根。** 下载的模块包与 Coda 同版本，用桌面更新的同一把 Ed25519 密钥签名。签名 payload 用 `kind` 区分（已有 `workbench`、`harness`、`science`，契约已预留 `news` 对应 `newsHostVersion = 3`，N2 补齐签名包下载链路），不同模块的签名不能互相冒用。不另建信任根，不放宽验签。每个模块有自己的宿主接口版本号，接口不兼容时加一。
5. **模块之间不互相导入。** 前端模块包只依赖宿主注入的接口（Work 是 `WorkbenchHost`、Harness 是 `HarnessHost`、Science 是 `ScienceHost`、News 是 `NewsHost`），不导入 `apps/*`，也不导入其他模块包。模块之间的联动（如在 Work 工作区里打开 Harness，从 Coda / Science 打开目标工作区，或从 News 跳转目标会话并预填只读调研草稿）由宿主转接，任一方不可用时，联动入口隐藏。
6. **一份能力实现。** 模块对外提供的能力仍按[工具规则](./rules/tools.md#工具化与-mcp)做成工具，由 Coda、内置 Agent 与对外 MCP 共用，不另建 Coda 专用或 MCP 专用实现。
7. **不做成模块的部分。** 以下部分都不可关闭或删除：宿主、Coda 对话、账号、设置、插件、记忆、接力，以及 codacli 内核。

### 3.2 独立 App（D8）

1. **同一套源码，按构建档组装。** 独立 App 与 Coda Bot 共用 Tauri 外壳源码与第 2 节的共用 Rust 核心，按构建档选择链接的产品后端与打包的前端：Coda Bot 链接全部产品后端，产品前端按需下载；独立 App 只链接本产品的后端，本产品前端随包打包。不为独立 App 另写宿主、账号、工具审查或更新实现。
2. **共用能力。** 账号登录（同一 SSO，沿用三租户规则）、模型网关与离线自定义供应商、工具注册与 `reviewToolCall()` 审查、对外 MCP、插件与更新，都与 Coda Bot 是同一份实现。Coda Bot 独有的能力（Coda 对话与人设、记忆、社交插件、Bot 协作与例行任务）缺省不进独立 App，需要时由该产品立项决定。
3. **身份与数据。** 每个 App 有自己的应用名、bundle ID、图标与数据目录（位置规则同[存储细则](./rules/storage.md#客户端数据)中的数据目录条，即 `coda_core::storage::DataRoots::resolve`），设置、会话与凭据各自独立，各自登录。Coda Bot 沿用现有的应用名、bundle ID `local.coda.desktop`、签名与安装位置；独立 App 的 bundle ID 在 7.6 确定，发布后不改。
4. **同机共存。** 同一台机器可以同时装 Coda Bot 与独立 App，二者可能打开同一个工程文件夹（工程身份仍是 `.coda.json`）。`coda_core::lease::Leases` 已对含 `.coda.json` 的工程目录经 `.coda/lease.{lock,json}` 跨进程与跨 App 互斥（M6A）；他端接管仍须用户确认。
5. **更新。** 独立 App 使用同一把更新密钥，签名内容须绑定 App 身份，不同 App 的更新包不能互相冒用。独立 App 使用带产品段的前缀 `stable-<product>-<平台>-<架构>-tauri-*`，由 `coda_core::update::AppTarget` 绑定 App 身份验签；Coda Bot 的现有前缀（`<channel>-<平台>-<架构>-tauri-*`）与清单不变。版本号沿用仓库统一版本。
6. **平台。** 独立 App 只有桌面版（Windows x64、macOS arm64、Linux x64）。
7. **不互相调用源码。** 独立 App 与 Coda Bot 是两个进程，不互相导入，也不直连对方的私有通道；需要联动时只经对外 MCP 等公开接口。

### 3.3 Rust 优先（D13 及 R0 深化）

1. 客户端各产品的后端、内核与**内置工具**统一用原生 Rust 实现（客户端遗留 `apps/desktop/server` 已退役，不得恢复）。新增客户端能力与内置工具的后端一律直接写在 Rust crate（`crates/codaRuntime::builtinTools` 等，严禁在 `packages/tools/*` 新建 TS 工具包），内置工具附带的 `.vue` 卡片与设置面板放 `apps/desktop/ui` 按需懒加载；原生内置插件按[注册表](../crates/codaRuntime/src/builtinTools/mod.rs)与编译特性装配（构建路线见 [`nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md)），客户端构建发版脚本待按 R4–R5 迁入 `crates/codaTask`（`cargo xtask`，尚未创建）。
2. 产品后端拆成可单独链接的 Rust crate（目录命名按 `AGENTS.md`，如 `crates/codaWork`、`crates/codaHarness`、`crates/codaScience`），这是独立 App 只链接本产品后端的前提。
3. 例外仅限两类：宿主无关的纯策略 TS（`packages/bot` 的提示词与 `reviewToolCall()`，构建期经 `oxc` 内嵌）与**用户自定义/第三方 v2 工具插件**（`.tool.js`）在 `codaPluginHost` 的 QuickJS 中运行；界面仍是 Vue。
4. 客户端与独立 App 运行时不打包 Bun，客户端编译、构建与打包发布工具链同步按 R1–R5 去 Bun 化。
5. 云端服务端与边缘 Worker（`services/relay`、`apps/site`、`services/workspace` 等）暂不纳入本条（D15），继续使用 Bun/TS。

## 4. 各产品的现状与目标

### 4.1 Coda Bot

桌面本机主人和已获主工作机授权的 iOS 用户可在电脑单聊输入栏选择 Codex 或 Antigravity。页面和聊天记录归 Bot，Rust 适配与 Harness 共用，独立授权，不依赖其前端包。[单聊立项与验收](./botLocalKernelsDesign.md)

- **现状**：
  - Coda（`/coda`）、Work（`/work`、`/workbench`、`/workspace`）、Harness（`/harness`）、Science（`/science`）与 News（`/news`）通过左侧垂直居中竖向一级入口胶囊（`modeSwitch.vue`）按路由切换（`apps/desktop/ui/src/lib/appMode.ts`）。
  - 首次启动直接落在 Coda，本机设备另有一次性的设置引导（`components/setupGuide/`，介绍各入口并记在设置 `setupGuideDone`）；设备互联、接力与手机不出现引导。
  - 「设置 → 模块」（`components/settings/panels/modules.vue`）按产品模块注册表管理 Coda for Work、Coda Harness、Coda for Science 模块包的下载、开关与删除，以及 Coda News 的开关（N1 为内置开关，关闭后同时隐藏 `/news` 入口与全局伴随抽屉）。

### 4.2 codacli 内核

[codacli](https://github.com/Waitforw1nd/codacli) 提供进程内模型循环。Coda 默认对话、Work 画布浮窗、团队、News 和手机本机对话使用该内核。Bot 单聊可选内核与 Harness、Science 的适用范围见[产品规则](./rules/products.md#内核)。

| 职责 | 归属 |
| --- | --- |
| 模型循环、工具调度、上下文压缩、流式事件、取消 | codacli `Engine` |
| 模型路由与凭据 | Coda 宿主：在线走 SSO 网关（令牌由 Rust 注入，见 `crates/codaCore`），离线按 `customProviderId` 路由；不用 codacli 自带的凭据与路由 |
| 工具注册与审查 | Coda 宿主：`crates/codaRuntime/src/registry/tools.rs`（`ToolCatalog`）注册，`packages/bot` 的 `reviewToolCall()` 审查；codacli 的 `[y/n/a]` 审批在 Coda Bot 内由宿主审查代替，不能放宽 |
| 会话存储 | Coda v2 JSONL，存在工作区里（随工程与 `~/.coda` 走，接力可读） |
| 身份、人设、权限模式、记忆、外部 MCP 客户端 | Coda 宿主（`packages/bot`、`crates/codaRuntime`） |

适配层 [codaKernel](../crates/codaKernel/readme.md)处理会话编解码、模型传输、工具回调和取消。桌面与原生 iOS 通过 Cargo 依赖链接内核。事件与会话格式见[跨语言契约](./developerWhitepaper.md#3-跨语言契约体系c1c4与原生内置工具规范)。

旧会话在首次续写前校验并转换为 Coda v2，无法无损转换时只读。桌面开发者设置提供内核状态和批量转换。iOS 本机对话、群聊和记忆由[移动宿主](../crates/codaRuntime/src/mobile/mod.rs)提供。

### 4.3 Coda for Work

[Work 前端](../modules/workbench/readme.md)提供首页（`/work`）、画布与文件面板（`/workbench`）、协作空间（`/workspace`）。素材按工程管理，画布通过 Coda Bot 浮窗使用 Agent。桌面按需安装签名包，独立 Work 应用内嵌界面。[协作空间模板](../services/workspace/readme.md)供用户自建和桌面一键部署。

- [画布工程](./crossDeviceHandoff.md)通过单端租约与接力支持单人跨设备使用。素材和清单留在执行电脑。
- [协作空间](./workWorkspaceDesign.md)支持本机 SQLite 或自建 Worker。协作使用文档版本、软锁和审稿流程。工具出口、授权与外部使用方式见[协作空间工具包](./workWorkspaceToolkitDesign.md)和[MCP 接入](./workspaceMcpGuide.md)。
- 独立应用使用 `coda-work` 和同一桌面组合根，交付边界见 7.6。

### 4.4 Coda Harness

Harness 前端在 [modules/harness](../modules/harness/readme.md)，由[桌面宿主](../apps/desktop/ui/src/lib/harness.ts)装配，支持按需下载或独立应用内嵌。历史 `/module/*` 地址重定向到 `/harness`。旧 DSH 兼容层已退役，现行 DeepSeek Harness 使用[本机 ACP 接入](./harnessDshDesign.md)。

- 本机单聊使用用户选定的[外部内核](./externalKernelDesign.md)。旧 Coda 会话只读，可选择外部内核继续。各内核的支持范围与安装方式见[内核管理](./harnessKernelManagerDesign.md)和[产品规则](./rules/products.md#内核)。
- 远程工程通过 [VPS 侧栏与镜像](./harnessRemoteDesign.md)连接。普通同步由用户手动发起，只传 Git 提交。[远程联调](./harnessRemoteLinkDesign.md)期间选定终端的文件同步按联调规则执行。
- 原生设备通过[可信接力](./rules/harness.md#可信接力)控制电脑上的会话。执行、授权和凭据留在电脑。

### 4.5 Coda for Science

[Science 前端](../modules/science/readme.md)由[桌面入口](../apps/desktop/ui/src/lib/science.ts)装配，[原生后端](../crates/codaScience/readme.md)负责论文工作区、文献库、绘图和知识检索。单聊与 Harness 共用[外部内核接入](./externalKernelDesign.md#6-science)，圆桌、OCR 与向量检索直接调模型。

工作区工具由宿主和 MCP 共用。入口包括 `openInScience`、`scienceOcrWorkflow`、`scienceManuscript` 和「文献情报员」预设。独立应用与签名包复用同一套前端，见[科研设计](./scienceDesign.md)。

### 4.6 Coda News

- **现状**：已随 `v0.2.1` 合入 `dev` 并落地 N1（N1a–N1d）桌面内置模块 MVP（详见 [`newsDesign.md`](./newsDesign.md)）：
  - 共享契约 `@coda/contracts/news`（`productModules.news`、`newsHostVersion = 3` 与 17 条 `/api/news/*` 前端登记路由）；
  - [云端聚合](../services/news/readme.md)使用独立 Worker、D1、Workflows 和定时触发器，负责抓取、预处理与编排。当前部署情况由维护者单独核验。
  - 本机原生引擎 `crates/codaNews`（`<data>/news/news.db` SQLite WAL、离线镜像、本地 RSS/Atom/JSON Feed 与 OPML、`NewsOutbound` 防 SSRF、正文清洗与 `ModelAuthority` 三口吻伴读流缓存）及 `crates/codaRuntime/src/routes/news/`（含 `guard::strictLocalWith` 与 4 源只读 `agentPulse`）；
  - 独立前端模块包 `modules/news`（`@coda/news`，`/news` 单栏全屏刊物台 + 全局伴随抽屉 `Cmd/Ctrl+Shift+N`、早晚报进度与收尾卡、`agentPulseBar` 一键跳回 Coda / Harness / 远程终端、`askCoda` / `sendToHarness` 只预填不发送草稿与 `MemoryStore` 沉淀）与 `apps/desktop/ui` 桌面内置宿主接线（接力选机页独立构建）。
- **目标**：
  - 资讯工具已接入。签名包按需下载与定时早晚报推送待实现，跨设备同步和独立应用仍需评估。

## 5. 代码归属

| 归属 | 目录 | 说明 |
| --- | --- | --- |
| Coda Bot 宿主 | `apps/ios`、`apps/desktop/{shell,ui}`、`crates/{codaCore,codaHost,codaPluginHost,codaContracts,codaRuntime,codaBundler}`、`crates/codaRemoteDesktop`（宿主机桌面远控，仅 `product-bot` 档链接）、`crates/codaDeviceScreen`（设备屏幕，仅桌面 `product-bot` 档链接） | 产品后端也在宿主中常驻（含 `builtinTools::{files,workspace}` 与 `/api/workspace/*` 等）；独立 App 共用同一外壳源码与这些 crate（3.2） |
| Coda Bot 本体与扩展 | `packages/{bot,host}`、`plugins/{toolScaffold,teams,teamScaffold,skills}` | 人设与权限审查、自定义工具插件、团队、技能、插件宿主契约（内置工具后端在 `crates/codaRuntime/src/builtinTools/`） |
| [Web 媒体画布](./webCanvasDesign.md) | `apps/web` | 画布和素材在当前浏览器，同源服务承接账号与媒体网关请求 |
| Coda for Work | `modules/workbench`（前端包）、`crates/codaWork`（后端引擎）、`services/workspace`（自建 CF Worker 模板）、`plugins/{nodes,nodeScaffold,ext,extScaffold}`、`packages/nodeShared` | 宿主中的常驻部分：工作区文件接口、内置 Agent 接口 `/api/agent/*`（以前的 Harness 会话也经它查看）、`crates/codaRuntime` 的工作台、协作空间（`routes/workspaceCollab/`、`builtinTools/workspace.rs`）与通用模块包路由（`routes/workbench.rs`）、前端 `lib/workbench.ts` 与 `lib/workbenchState.ts` |
| Coda Harness | `modules/harness`（前端包，含 `src/remote/` 远程侧边栏、`src/acp/` 本机内核会话与 `src/cc/` 远程 Claude Code、Codex 与 Antigravity 会话视图）、`crates/codaHarness`（后端：`harnessSpec` 与 `remote/` 远程 VPS 中枢） | 宿主中的常驻部分：`crates/codaRuntime/src/routes/harnessRemote/`（`/api/harness/remote/*`）与 `routes/harnessRelay/`（手机接力），均仅 `harness` feature；`routes/harnessGit.rs`（`/api/harness/git/*`）、`routes/workbench.rs`（通用模块包分发）、前端 `lib/harness.ts` 与 `lib/harnessState.ts` |
| 外部内核接入（Harness 与 Science 共用） | `crates/codaLocalKernel`（`acp/` 接 `agy`、`dsh` 以及 Harness 使用的 [Claude Code](../crates/codaLocalKernel/src/acp/claude.rs)、[Grok Build](../crates/codaLocalKernel/src/acp/grok.rs) 和[通用 ACP](../crates/codaLocalKernel/src/acp/generic.rs)、`codex/` 接本机 Codex、`kernels/` 安装与更新、`assets/dsh/` 内嵌「Coda 模型路由」插件）、前端 `apps/desktop/ui/src/components/kernels/` 与 `lib/{kernelPrefs,kernelAcp,localKernels}.ts` | 宿主中的常驻部分（`localKernel` feature，由 `harness` 与 `science` 带入）：`crates/codaRuntime/src/routes/harnessAcp/`（`/api/harness/acp/*` 严格本机路由，含 `dsh` 与 Codex 共用的[内核操作](../crates/codaLocalKernel/src/action.rs)）、`routes/harnessKernels/`、`kernelToolkit/`（随会话授权的工具包）、`kernelTurn/`（执行一轮对话，Bot 单聊共用）与 `modelBridge/` |
| Coda for Science | `modules/science`（前端包）、`crates/codaScience`（后端，D14） | 宿主侧常驻接入：`crates/codaRuntime/src/routes/science/`（含单聊 `chat/`）、`lib/science.ts`、`lib/scienceState.ts`、`openScience.ts`、`crates/codaRuntime/src/routes/workbench.rs`（通用模块包分发）与 `@coda/bot` `"science"` 工具组 |
| Coda News | `modules/news`（前端包）、`crates/codaNews`（本机引擎）、`services/news`（CF Worker 公开只读聚合） | 宿主侧常驻接入：`lib/news*.ts`、`components/news/newsDrawerHost.vue`、`components/bot/newsMark.vue`、`crates/codaRuntime/src/routes/news/`（17 条 `/api/news/*` 与只读 `agentPulse`）、`packages/contracts/src/news.ts` |
| codacli 内核 | [Waitforw1nd/codacli](https://github.com/Waitforw1nd/codacli) | 本仓库的接入面：`packages/agentKernel`、`@coda/contracts` 的 `kernelEvent` 与 `sessionFile`、`crates/codaKernel`（codacli `Engine` 嵌入适配层）、`crates/codaRuntime/src/history/legacy.rs`（旧 pi 格式转换） |
| 仓库工具 | [工作区脚本](../scripts/workspace/readme.md)、[本地更新服务](../scripts/updateServer/readme.md) | 代码查询、统一版本、插件工作区调度与本地更新文件分发 |
| 系列共用基础 | [通用控件](../packages/ui/readme.md)、[对话展示](../packages/botUi/readme.md)、`packages/{contracts,docEditors,serverKit,file,providers,media,music,musicServer,asr,ffmpeg,modelIcons,i18n,identity,tokens}` | 契约、通用文档编辑器共享包（仅桌面）、文件、模型与媒体协议、通用身份与 OIDC、多语言与设计 Token |
| 系列共用服务端 | `services/{relay,relayBrowser,telemetry,feedback,news}`、`apps/site` | 不属于任何单一产品（`services/news` 为公开只读科技/AI 聚合服务） |

新增代码先按上表判断归属。跨产品共用的放进“系列共用基础”或宿主，不放进某个模块包。内核能力在 codacli 仓库实现，本仓库只写适配，不在两处各写一份。新增后端按 3.3 优先写在 Rust。

## 6. 命名与标识

- **显示名**：产品全称为 Coda Bot、Coda Harness、Coda for Work、Coda for Science、Coda News；一级入口文案为 Coda、Work、Harness、Science、News（品牌名不翻译）。内核名为 codacli。
- **产品 ID**：`bot`、`harness`、`work`、`science`、`news`。新代码、设置键、路由与签名 `kind` 都用这组 ID（`news` 在 N1 为桌面内置模块，N2 补齐签名包 `kind: "news"`）。`cli` 不是产品 ID（D12），也不再用作签名 `kind`。旧内核设置 `"pi" | "codacli"` 只作读写兼容。Work 前端标识沿用 `@coda/workbench`、`kind: "workbench"`、`settings.workbench.enabled`，路由已重构为 `/work`（首页）、`/workbench`（画布工作台）与 `/workspace`（协作空间），详见 [`workWorkspaceDesign.md`](./workWorkspaceDesign.md) §2.1。
- **旧标识兼容**：以下旧标识只作兼容读取，新代码不再使用：

| 旧标识 | 实际指 | 现行处理 |
| --- | --- | --- |
| `appMode` 的 `"harness"`（本地存储 `coda.appMode`） | Coda for Work | 读到旧值时迁移为 `"work"` |
| 设置 `botModeChoice` 为 `"harness"`、`codaWork.harness` | 旧首次分屏选 Work、旧 Harness 选择 | 只作老用户升级时判断是否维护 Work / Harness 模块包的线索（`routes/workbench.rs`），不再用于切换 |
| Coda 工具 `openInHarness` | 在 Coda for Work 中打开工程 | 工具名不改（会话历史与 `reviewToolCall()` 登记沿用），只改描述 |
| 路由 `/module/:name?` | Coda Harness | 重定向到 `/harness` |

## 7. 后续工作路线

| 范围 | 已落地 | 待验收或后续工作 |
| --- | --- | --- |
| [Bot 生活助手](./lifeAssistantDesign.md) | 五阶段已在立项分支接入，iOS 开发版已签名安装。[智能记账与生活记忆](./lifeAssistantDesign.md#智能记账与生活记忆)已确定子钱包历史预览和按内容选择云同步，预算系统暂缓 | 跨设备和平台联验，SQLite 迁移、钱包、生活云同步、本机清理保护与自动记账校准待实现 |
| [工程目录与平台共享](./platformLayoutDesign.md) | 五阶段迁移已合入 `dev`，包括应用入口、共享界面与移动宿主、服务、产品模块、插件和工程工具 | [各交付场景](./platformLayoutDesign.md#5-分期与验收) |
| M0–M2、M7 | 模块登记、独立 Harness 前端与浏览器接力入口见 7.1、7.2、7.7 | 真实设备登录、选机与续签 |
| M3–M5 | 进程内 codacli 与旧会话转换见 7.3、7.4。终端发行已停止，见 7.5 | 旧会话无损转换和只读保护 |
| M6 独立桌面应用 | 三种产品均有构建档，共用宿主、工程租约与更新校验，见 7.6 | 首个独立 App 发布前须经用户同意。Work 和 Harness 分别立项，发布验收须经用户同意 |
| [原生 iOS](./iosNativeDesign.md) | 本机对话、群聊与记忆，四个模块接力电脑 | 真机前后台、跨账号隔离与[可信接力](./harnessRelayDirectDesign.md) |
| [Bot 单聊](./botLocalKernelsDesign.md)与[主工作机](./botContinuity.md) | 桌面可选本机 Codex 或 agy，执行归属随会话保存 | 跨设备同步、占用与中断恢复 |
| [Work 协作空间](./workWorkspaceDesign.md) | W1、W2 部分能力和[协作工具包](./workWorkspaceToolkitDesign.md) | 真实账号自建、工具授权与离线恢复。巡检提醒待实现 |
| [原生文档](./codaDocsDesign.md) | D0a–D5 覆盖 Word、Excel、PDF、PPT 和画布文件节点 | 三端图形界面、真实样本、保存冲突和进程交接 |
| [Harness 远程](./harnessRemoteDesign.md) | 远程工作树、[工具](./harnessRemoteToolkitDesign.md)、[联调](./harnessRemoteLinkDesign.md)和[终端会话](./harnessTermViewDesign.md) | 真实主机、断线恢复、远端 Codex 与跨平台复验 |
| [外部内核](./externalKernelDesign.md) | Harness、Science 单聊使用外部内核。具体支持范围见 [ACP](./harnessAcpDesign.md)、[dsh](./harnessDshDesign.md) 和 [Codex](./harnessCodexDesign.md) | 真实账号、三端运行和[内核管理](./harnessKernelManagerDesign.md) |
| [Science](./scienceDesign.md) | S1 科研工作区及 macOS 独立应用构建档 | 付费多模态生成与 Windows、Linux 独立安装包 |
| [News](./newsDesign.md) | 桌面内置资讯页、伴随抽屉、资讯工具和[信源同步](./newsOfficialFeedDesign.md) | 真实信源和多平台界面待验，签名包下载与定时推送待实现 |
| [原生工具与构建链](./nativeToolsAndRustBuildDesign.md) | R1–R3 已完成 | R4–R5 的 Rust 工程工具与构建链迁移待实施 |

### 7.1 M1：入口与命名（已完成）

产品模块注册表在 `@coda/contracts/productModules`（模块 ID、显示名、签名包 `kind`、宿主接口版本、是否可删除与支持平台，宿主前后端只从这里读取）；一级入口取代模式切换；首次启动落在 Coda，本机设备先显示设置引导（`components/setupGuide/`）；「设置 → 模块」按注册表列出模块；旧标识兼容见第 6 节。

### 7.2 M2：Harness 拆包与移除 DSH（已完成）

Harness 前端为 `modules/harness`（经 `lib/harness.ts` 的 `loadHarness()` 加载）；模块包的下载、验签与删除是按 `kind` 区分的通用实现（`crates/codaRuntime/src/routes/workbench.rs`），只有一个信任根；DSH 兼容已删除，不得恢复。

### 7.3 M3：codacli 融合接入

本节说明 codacli 嵌入宿主的接线语义与运行边界（Tauri 单 Rust 宿主现状亦见 §4.2 与 §7.4）。

- **Cargo 来源与宿主集成**：`crates/codaKernel` 进程内链入 `coda` 与 `coda-protocol`（现用版本来自上游集成线），由宿主注入模型传输、工具审查/执行与会话存储，不经过独立子进程 HTTP 接口。旧 pi 会话在首次续写前按 [`packages/agentKernel/readme.md`](../packages/agentKernel/readme.md)“历史转换”规则校验并无损转为 Coda v2 JSONL（原件保留，无法无损表示时维持只读）。桌面模型传输接入 Chat Completions、无状态 Responses（`store: false`，思考档与加密思考项随同轮工具续轮回传，输出预算至少 16 token）与 Anthropic Messages，取消与重试遵循宿主 B4 通道约定；`custom:magpie:*` 仅本机可用、接力禁止使用，普通自定义供应商由钥匙串凭据代理。
- **上下文预算与自动压缩**：[输出预留](./memoryAndContext.md)按有效窗口、模型输出上限与协议下限计算，按当前分支投影（最近有效助手用量加之后消息估值，含系统提示与工具声明；预检按 UTF-16 每 4 单位约 1 token、图片每张约 1200 token 估算）在轮前及回合内请求边界判断是否先执行无工具摘要；首轮本地预检返回 `MODEL_CONTEXT_LIMIT` 时按 `overflow` 压缩并重试一次（二次仍超限提示中文错误）。`compaction: false` 关闭自动压缩；`shouldCompactEarly` 在连续两次压缩的压后用量均超过各自压前用量 90% 时暂停提前压缩，并在记录一次有效压缩后恢复。已转换的 pi 系统行与压缩保存的 `systemMessage` 在模型投影中省略，统一由宿主提供当轮系统提示与工具集合。
- **回合插话、工具审查与附件裁剪**：回合内追加文字、群聊发言与子会话报告按到达顺序进入队列，在请求边界整批预检落盘后投递，结束或取消时按原序取回未投递项（队列驻留内存，进程意外退出无跨进程恢复保证）；`setActiveTools()` 在下一次请求边界更新工具声明，并在审查与执行阶段复核启用状态。工具正常结果经脱敏快照与 C3 `toolResult` 信封保存；通过 `reviewToolCall()` 审查的工具抛出普通异常时以脱敏 `isError: true` 结果交回模型续轮，审查拒绝、显式取消或控制通道故障则终止本轮。工具调用满 3 步或耗时达到 15 秒追加 `codaToolProgressNote`，长上下文按边界执行早期工具输出裁剪（`codaPrune`），归档保留原始正文；工具图片存至 `.agent/attachments`，C3 正文仅写附件引用，单轮内联超 20 MiB 或预计请求超 32 MiB 时按出现顺序卸载最早观察并持久化 `codaImageOffload`。
- **已知限制**：含旧版 pi 用户图片记录或异常声明的归档保持只读；对既有投影增删、重排或修改工具正文以外字段会返回 `KERNEL_CONTEXT_UNSUPPORTED`，需重新发起回合；按自定义网关路径识别协议与部分网络错误提示仍有待细化。

### 7.4 M4：替换 pi

历史与压缩估算、文件与终端工具、模型协议驱动与官方模型目录均已迁出 pi 适配器，由宿主原生实现。桌面的 Bot、Work 与团队对话统一使用 codacli，开发者设置保留内核状态展示与旧会话一键转换入口；旧配置值仅作读写兼容，`/module/piCodingAgent` 重定向至 `/harness`。

- **媒体与兼容边界**：`@IMAGE` / `@MASK` 提及采用宿主校验后的工作区快照，账号模型图像能力随目录配置透传，自定义离线与 Magpie 模型仅在明确声明图像输入时放行；视频不写入 C3 内容块。运行中系统提示与会话上下文变更后，须重新发起回合生效。
- **模型目录来源与许可**：官方聊天模型目录维护于托管表（源自 `pi-ai` v1.5.0 各内置供应商聊天表去重整理，保留精确模型 ID、上下文窗口、最大输出与思考档位，更新只增不删，不按前缀猜测）。

<details><summary>模型目录摘录许可（MIT）</summary>

Copyright (c) 2025 Mario Zechner

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

[上游 v1.5.0 许可](https://github.com/earendil-works/pi/blob/v1.5.0/LICENSE)

</details>

- **节点**　节点统一经 `useNode().ai.generate()` 调用 `/api/ai/generate` 处理单轮传输，在线账号凭据与网关请求由宿主处理。

### 7.5 M5：Harness CLI 形态分发（已停止）

终端程序 `coda` 就是 Coda 内核的终端版。Harness 移除内置内核后，它不再随版本构建、签名和发布，npm 包 `@codabot/cli` 不首发（[`XK-Q7`](./externalKernelDesign.md#9-已确认的取舍)）。Coda Bot 的发布说明仍记录所链入的 codacli 提交。

### 7.6 M6：独立 App

按产品逐个开放，每个产品满足开工条件后单独实施。共用底座（跨 App 工程租约、`AppTarget` 更新验签、构建档、后端拆 crate 与独立前端装配）已落地；`Coda for Science` 已完成 macOS arm64 独立 App 本机共存验证（Windows / Linux 与对外发布归 S3），**`Coda for Work` 与 `Coda Harness` 的独立桌面 App 须分别单独立项开发后再对外发布**。

1. **构建档**：`apps/desktop/shell/scripts/desktopConfig.ts` 按 `CODA_APP_PRODUCT`（`"bot" | "work" | "harness" | "science"`，缺省 `"bot"`）汇总产品构建档，与 `coda_core::update::AppTarget` 一一对应：`bot`（`Coda Bot` / `local.coda.desktop` / `product-bot`）、`work`（`Coda for Work` / `local.coda.work` / `product-work` / 内嵌 `@coda/workbench` 并停用 Harness）、`harness`（`Coda Harness` / `local.coda.harness` / `product-harness` / 内嵌 `@coda/harness` 并停用 Workbench）、`science`（`Coda for Science` / `local.coda.science` / `product-science` / 内嵌 `@coda/science` 并停用 Work 与 Harness）。`apps/desktop/ui` 按 `VITE_CODA_PRODUCT` 在独立 App 下直接进入自身主路由（`/work`、`/harness` 或 `/science`），不挂载 `botMode` 与左侧垂直居中 `modeSwitch`，隐藏不适用模块页、退出按钮，且前后端均已剔除个人伴侣与社交连接器（`fishPet`、`mailbox`、`qqOfficial` 仅在 `bot` 特性下启用）。
2. **拆 crate**：产品后端为 `crates/codaWork`（`coda-work`）、`crates/codaHarness`（`coda-harness`）、`crates/codaScience`（`coda-science`）与 `crates/codaNews`（`coda-news`），`crates/codaRuntime/Cargo.toml` 以 `default = ["bot", "work", "harness", "science", "news", "remoteDesktop", "deviceScreen"]` 及同名 features（产品后端 crate 均为 `optional`）按构建档控制路由暴露与依赖链接；外部内核接入 `crates/codaLocalKernel` 经 `localKernel` 由 `harness` 与 `science` 带入，独立 Science App 不链接 `coda-harness`。Coda Bot 链接全部产品 crate，前端登记路由见 `packages/contracts/frontendApi.json`。
3. **跨 App 工程占用**：`coda_core::lease::Leases` 对含 `.coda.json` 的工程目录同步 `.coda/lease.{lock,json}` 文件锁（按 `appName` 展示占用方），`native.rs` 启动时注入各产品 `setAppName`。
4. **更新**：独立 App 使用带产品段的前缀 `stable-<product>-<平台>-<架构>-tauri-*`（由 `coda_core::update::AppTarget` 与 `releaseShared.ts`/`signUpdate.ts` 绑定验证）；`selfBuild.ts`、`publishRelease.ts` 与 `releaseNotes.ts` 支持按 `CODA_APP_PRODUCT` 发布独立版本（tag 为 `<product>-v<版本>`，不上传 Coda Bot 专属模块按需包，不覆盖 Coda Bot 的 GitHub `latest`）。Coda Bot 的现有前缀与清单不变。
5. **账号**（已定）：独立 App 统一沿用 SSO 已登记的公开原生客户端 `codaDesktop`（回环回调 `http://127.0.0.1:{port}/oidc/callback`），无需修改 SSO；本机系统钥匙串与数据目录按各自独立的安装位置、`identifier`（`local.coda.<product>`）及独立 App vault profile 自然隔离。
6. **验证**：三个桌面平台构建与启动（Windows 在 Windows 构建机）；同机同时安装 Coda Bot 与独立 App 时，同一工程的占用与接管；更新包不能跨 App 安装；独立 App 安装包不含 Bun。

### 7.7 M7：Work 退出线上 Web（已完成）

浏览器接力选机页只提供浏览器接力。工作台与其他模块由连接的电脑提供，入口服务见[浏览器接力](./cloudRuntime.md)。

## 8. 已定决策

**2026-11-25**

| 编号 | 问题 | 决定 | 落实位置 |
| --- | --- | --- | --- |
| D1 | codacli 仓库 | [Waitforw1nd/codacli](https://github.com/Waitforw1nd/codacli)（2026-12-11 由 NoHumanCode 改名）。内核只在该仓库实现，本仓库的 `crates/codaKernel` 改作适配层 | 4.2、第 5 节 |
| D2 | 接入形态 | 深度融合，接替 pi 的位置：进程内链接，模型路由、工具审查、会话存储与身份由宿主负责（具体为本文建议） | 4.2、7.3 |
| D3 | 会话格式 | 替换版本兼容旧 pi 会话，并提供一键转换 | 7.3 |
| D4 | CLI 一级入口 | 没有。codacli 在 Coda Bot 里是底层内核；终端程序在终端直接调用（D12 后归入 Harness，2026-12-26 起停止发布） | 第 1 节、3.1、4.2 |
| D5 | CLI 分发 | 已停止随桌面产品分发，npm 首发计划终止 | 7.5 |
| D6 | 首次启动分屏 | 去掉，改用现有设置引导介绍 | 4.1、7.1 |
| D7 | Harness 的浏览器入口 | 选机页独立交付，进入电脑后由电脑提供模块 | 3.1、4.4 |

**2026-12-01**

| 编号 | 问题 | 决定 | 落实位置 |
| --- | --- | --- | --- |
| D8 | 家族产品的安装形态 | Harness、Work、Science 都可作为独立桌面 App 安装，也可作为模块包装进 Coda Bot；两种形态共用同一套源码与 Rust 核心，按构建档组装 | 第 1 节、3.2、7.6 |
| D9 | Coda for Science | 作为家族产品独立出来，单独立项开发；仅桌面 | 第 1 节、4.5、S0 |
| D10 | Work 的协作与平台 | 单人画布支持跨端接力，团队协作空间支持离线和自建。工程由电脑管理 | 4.3、7.7 |
| D11 | Harness 定位 | 面向专业开发者的编程工作台，旧兼容层退役，本机 DeepSeek Harness 经 ACP 接入 | 4.4、7.2 |
| D12 | Coda CLI 的去向 | 并入 Harness，作为 Harness 的 CLI 形态（2026-12-26 起停止发布，`XK-Q7`）；内核名保留 codacli；`cli` 不再是产品 ID | 第 1 节、4.2、第 6 节、7.5 |
| D13 | 实现语言 | 客户端的后端与内核尽量用原生 Rust | 3.3 |
| D14 | Coda for Science 的代码位置 | 放本仓库，共用 Rust 核心、统一版本与发布链路 | 4.5、第 5 节 |
| D15 | 服务端是否纳入 Rust 优先 | 暂不纳入，先不处理；`services/relay` 等服务端继续用 Bun/TS | 3.3 |

2026-12-26 起 Harness 与 Science 移除内置内核，取舍见[外部内核设计第 9 节](./externalKernelDesign.md#9-已确认的取舍)。

## 9. 实施时需同步修改的规范条目

按[文档与规则](../AGENTS.md#文档与规则)同步涉及的总纲条目、领域文档、目录说明、[文档地图](./docMap.md)和[根目录介绍](../README.md)。独立应用对外发布和 News 签名包接入时，补齐发布范围和工具组说明。
