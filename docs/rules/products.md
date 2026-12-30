# 产品、内核和客户端技术栈

[返回仓库总纲](../../AGENTS.md) · 本页是总纲的强制细则，路径以仓库根为准。产品定位、现状与路线见[产品系列](../productFamily.md)，本页只写约束。

## 应用与服务

- [应用](../../apps/readme.md)和[服务](../../services/readme.md)各自独立，各工程互不穿透源码。
- 在线 OIDC 身份认证服务与 `/v1` 模型网关是独立的外部服务。本仓客户端、`services/relayBrowser` 与 `services/relay` 只经标准 HTTP / OIDC 接口与它们交互。
- 云端 Bun 服务端的路由生成、响应格式、校验中间件与多语言复用 `@coda/server-kit`。前后端共享契约与工程清单放 `@coda/contracts`，跨端音乐目录与歌词服务放 `@coda/music-server`。
- 顶层 `deploy/` 只放用户自部署用的标准基础设施模板（如 `deploy/selfHostedTurn/`），不含二进制产物，不入客户端安装包。

## 产品组成

- 新代码按[产品系列第 5 节](../productFamily.md#5-代码归属)确定归属。
- Coda Bot 是产品主体，不可关闭或删除。
- Harness、Work、Science 仅桌面，都可作为独立桌面 App 安装，也可作为模块装进 Coda Bot。News 是 Coda Bot 的桌面内置模块，接力选机页、移动客户端和独立桌面 App 均不安装该模块。iOS 上的同名入口只访问电脑（见[设备支持](#设备支持)）。
- 模块的装配、签名、关闭与删除见[模块包](./modules.md)。
- 两种安装形态共用同一套外壳源码与 Rust 核心，按构建档组装，不为独立 App 另写宿主、账号、审查或更新实现。同机共存时工程占用须跨 App 生效。独立 App 的更新用同一把密钥，签名须绑定 App 身份，不能互相冒用。
- Work 的画布协作先限定为单人跨设备。团队协作空间采用离线本地与自建 Cloudflare Worker（`services/workspace`）双形态。

### 产品 ID 与兼容标识

- 产品 ID 为 `bot`、`harness`、`work`、`science`、`news`。新代码、设置键、路由与签名包 `kind` 都用这组 ID（`news` 的签名包 N2 补齐）。
- Work 沿用旧标识：前端包 `@coda/workbench`、`kind: "workbench"` 与 `settings.workbench`，路由为 `/work`（首页）、`/workbench`（画布工作台）与 `/workspace`（协作空间）。
- 前端 `appMode` 统一为 `"bot" | "work" | "harness" | "science" | "news"`，旧本地存储 `"harness"` 自动迁移为 `"work"`。
- Coda 工具名 `openInHarness` 保留以兼容会话历史，职责是在 Work 中打开工程。
- 旧设置 `codaWork.harness` 仅作老用户升级时维护 Harness 模块包的线索，不再用于切换 harness。

## 内核

| 对话 | 使用的内核 |
| --- | --- |
| Bot、Work、团队、News、手机本机 | codacli |
| Harness 与 Science 单聊 | 用户选定的外部内核：官方 `agy acp`、本机 DeepSeek Harness `dsh --profile acp`、本机 Codex CLI `codex app-server --stdio`。Harness 还可选择本机 [Claude Code](../harnessAcpDesign.md#本机-claude-code) 或 [Grok Build](./harness.md#grok-build)，桌面 Harness 另可选择主人[登记的标准 ACP 内核](./harness.md#访问范围) |
| [桌面主人与主工作机可信接力的 Bot 单聊](./bot.md#单聊本地内核) | 默认 codacli，可改选 Codex 或 agy |

### codacli

- 以进程内链接融合进宿主，不单列为产品，没有一级入口，不可关闭或删除。Cargo 依赖固定在上游的指定提交，见[适配层说明](../../crates/codaKernel/readme.md)。
- 内核能力只在 codacli 仓库实现，本仓库只写适配。模型路由、工具注册与 `reviewToolCall()` 审查、会话存储与身份由宿主负责。
- 开发者设置显示内核状态并提供旧会话转换，`settings.agent.kernel` 的旧值只作兼容。
- Harness 与 Science 单聊不使用它，以前的 Coda 会话只读（见[外部内核设计](../externalKernelDesign.md)）。
- 它的终端程序 `coda`（含 npm 包 `@codabot/cli`）不再构建、签名和发布。

### 外部内核

运行约束见[外部内核规则](./harness.md#acp-和本地内核)。

- 只开放给上表后两行。Harness 与 Science 由用户选定内核，没有可用的就引导安装或登录，不回退到 codacli。
- 在 Harness 与 Science 里只限本机桌面主人的交互会话（含按[可信接力](./harness.md#可信接力)逐台批准的原生设备），不得用于后台任务。例外只有两项，都只在 Coda 开着时运行，Codex 与 `dsh` 可自动处理，`agy` 须主人逐条点击：主人开启[远程联调](./harness.md#远程联调)后的来信，以及主人的 Harness 会话之间的[会话互通](./harness.md#会话互通)与[会话工作流](./harness.md#会话工作流)。
- `agy` 不接任何模型代理。`dsh`、Codex 与 Harness 中的[本机 Claude Code](../harnessAcpDesign.md#本机-claude-code)、[Grok Build](./harness.md#grok-build) 可经[本机模型桥](./identity.md#本机模型桥)使用 Coda 账号模型与自定义模型。凭据与协议转换只在 Rust，Codex、Claude Code 和 Grok Build 同时保留自身原生登录与模型。
- Science 的圆桌、OCR 与向量检索仍直接调模型。
- 旧 DSH 兼容层不恢复。

## 设备支持

- 当前维护 Windows、macOS、Linux 桌面端与原生 iOS / iPadOS。三个桌面系统共用 `apps/desktop`，系统差异遵循[平台适配](./release.md#依赖与平台适配)。
- 独立 Web 客户端 [`apps/web`](../../apps/web/readme.md) 提供浏览器本地媒体画布，图片、音乐和视频生成经[账号网关](./identity.md#在线网关)。桌面 WebView、官网与浏览器接力沿用各自的职责。
- Android 客户端 [`apps/android`](../../apps/android/readme.md) 处于预留期，仅放 `readme.md`，不登记为可运行、构建或发布的客户端。
- Web 与桌面优先共用 Vue 组件和通用交互，Android 启用时与 iOS 优先共用 Rust 移动业务、接口契约和设计资源。平台负责各自的系统适配与界面呈现，路径方案见[工程目录与平台共享](../platformLayoutDesign.md)。
- iOS / iPadOS 26 起使用 `apps/ios` 原生 UIKit 和单 Rust 宿主，本机支持独立对话、群聊与记忆。电脑上的会话从会话一览直接打开，仍由电脑执行。四个模块入口只访问电脑，Work 限协作空间。详见[原生 iOS 设计](../iosNativeDesign.md)。

## Rust 优先

- 遗留 Bun 后端（`apps/desktop/server`、`packages/mcp`、`packages/dshHarness` 及 v1 工具插件构建）与桌面 DSH 兼容层已退役，不得恢复。
- 客户端各产品（Tauri 桌面与原生 iOS）的后端、内核与内置工具统一用原生 Rust 实现，新增能力一律写在 Rust crate。内置工具的位置见[工具规则](./tools.md#内置工具与插件)。
- 上条唯一的例外是随桌面内嵌的 `dsh` 插件「Coda 模型路由」（`crates/codaLocalKernel/assets/dsh/`），因为 `dsh` 只认 JS 插件，而 Rust 原生扩展须随 `dsh` 版本逐平台编译。它运行在用户自己的 `dsh` 进程里，只做与模型桥之间的传输，并补上 ACP 没有、只能在 `dsh` 进程内完成的会话操作与逐项确认，不含模型协议代码与上游凭据，不读写磁盘（见[设计 §5.2](../harnessDshDesign.md#52-插件形态与覆盖层)）。
- 宿主无关的纯策略 TS（`packages/bot`）与用户自定义、第三方 v2 工具插件（`.tool.js`）在 `crates/codaPluginHost` 的 QuickJS 中运行。
- 客户端运行时与独立 App 均不打包 Bun。客户端代码、脚本与 `build.rs` 严禁新增 `Bun.*`、`bun:*`、`@coda/file/bun`、`@types/bun` 或调用 `bun`。现有的客户端开发、构建与发版脚本在[去 Bun 路线](../nativeToolsAndRustBuildDesign.md) R4–R5 落地前仍由 Bun 运行。
- 云端服务端与边缘 Worker（`services/relay`、`apps/site`、`services/workspace`、`services/news` 等）继续用 TypeScript / Worker 原生运行。

## 外部项目只作参考

- 技术栈与仓库保持统一：客户端宿主、内置工具与构建发版工具链用 Rust，云端服务端用 Bun / TypeScript / Express，前端用 Vue，内核用宿主选定的内核。
- 外部项目按本规范重写，不搬运其目录、依赖与锁文件。
