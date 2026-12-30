# 双端模块边界

原生 iOS 的 Swift 界面与 Rust 入口在 [apps/ios](../apps/ios/readme.md)。它与 Vue 客户端共用接口与 Rust 业务，四个模块只消费电脑接力，没有桌面模块包。

[浏览器接力](./cloudRuntime.md)提供登录与选机。工作台、Agent、插件安装和本机工具只在客户端。

Bot 可调用的桌面模块工具由 [Rust 宿主](./botLocalKernelsDesign.md#模块调用)统一装配。[Harness 本机工程](./botLocalKernelsDesign.md#harness-本机工程)与 Work 页面工程各自使用原有登记来源。

## 当前共享边界

桌面通过[通用控件](../packages/ui/readme.md)和[对话展示](../packages/botUi/readme.md)的公开入口装配界面。产品模块继续从宿主取得组件，复用同一 Vue 实例和浮层顺序。文件地址、附件生命周期和权限由各调用方处理。

| 模块 | 公开入口 | 职责 |
| --- | --- | --- |
| 媒体协议 | `@coda/media/types` | 纯 `modelId` 生成请求、引用素材、生成结果及存储接口，不包含供应商选择、工作台和绝对工作目录 |
| 媒体参数 | `@coda/media/validation` | 图片、视频、音频请求校验，沿用参数和相对资源路径限制 |
| 生成核心 | `@coda/media/generation` | 请求转换、静态协议调用、输出校验和失败回滚；协议与存储由宿主注入 |
| 媒体内容 | `@coda/media/assets` | 媒体类型识别、结果解码、下载和大小上限；不负责磁盘保存 |
| 媒体客户端 | `@coda/media/client` | 单次提交、批量查询、取消和暂时断线处理，不依赖 Vue、Pinia 或工作台 |
| 网关协议 | `@coda/providers/media/newApi`、`@coda/providers/chat` | 服务端在线图片/视频/音频与文本协议适配（文本按模型声明在 OpenAI 系列、`anthropic-messages`、`google-generative-ai` 间选路），不读取用户供应商配置 |
| 模型声明 | `@coda/providers/compat` 的 `modelCatalogEntrySchema` | 在线模型目录与客户端共用的严格校验；客户端只消费已校验的 `modelSpec` |
| 媒体兼容层 | `@coda/providers/compat` | 图片/视频/音频固定通用端口契约、离线自定义 BaseURL/Key 路由，以及五大核心模型家族（Seedance、海螺、Suno、MiniMax Music、Lyria）、图片与语音官方端口适配转换；详见 [兼容层规范](./mediaCompatibilityLayer.md) |
| 本地引用读取 | `crates/codaRuntime/src/media/` | 在已授权工作区内读取并校验媒体引用，不承担旧供应商生成落盘 |
| 持久任务 | [Rust 媒体任务](../crates/codaRuntime/src/media/tasks.rs) | 在工作区记录任务，按原标识查询与恢复 |
| Work 前端 | [`@coda/workbench`](../modules/workbench/readme.md) | 首页、画布、文件面板与协作空间，由 [loadWorkbench](../apps/desktop/ui/src/lib/workbench.ts) 注入宿主能力 |
| Harness 前端 | [`@coda/harness`](../modules/harness/readme.md) | 编程会话、工程和远程终端，由 [loadHarness](../apps/desktop/ui/src/lib/harness.ts) 装配 |
| Science 前端 | [`@coda/science`](../modules/science/readme.md) | 论文工作区、文献、研讨与图表，由 [loadScience](../apps/desktop/ui/src/lib/science.ts) 装配 |
| News 前端 | [`@coda/news`](../modules/news/readme.md) | 桌面内置资讯页与伴随抽屉，由 [loadNews](../apps/desktop/ui/src/lib/news.ts) 装配 |
| 接力 | [登录与选机](../services/relayBrowser/readme.md) · [中继](../services/relay/readme.md) | 浏览器先选机，再由中继转发所选电脑的页面与请求。原生 App 独立接入中继，见[跨端交接](./crossDeviceHandoff.md#4-跨端接力) |

模块的构建档、安装与退出流程见[模块细则](./rules/modules.md)。宿主接口版本由[桌面契约](../packages/contracts/src/desktop.ts)声明。

核心模块不从 `apps/*`、节点脚手架或工具插件反向导入。宿主通过公开子路径使用核心，节点和工具再通过现有宿主接口调用业务。音频工作台由 `@coda/node-shared/audioWorkbench` 提供：前端使用标准 Vue 3、Element Plus、Web Audio API 与纯 TS FFT/ZIP 完成即时试听、波形与频谱分析，剪辑导出、变速变调与多格式转换统一经宿主 FFmpeg（`useNodeFfmpeg()`）执行，并通过工作区接口写入新素材和创建普通音频节点。

`@coda/tools-scaffold/runtime` 与媒体工具公开同一组纯 `modelId` 类型和校验；旧 `[providerId, modelId]` 只在读取旧选择值时取第二项。`@coda/task-queue`、动态供应商目录、余额/估价刷新和本地直连生成装配已删除。

## 本地与云端的适配方式

生成核心不接收 `directory`，只通过 `MediaStorage` 读取引用和保存结果。客户端本机通过系统浏览器完成 OIDC 授权码 + PKCE 登录，在系统钥匙串中密封保存访问令牌，将在线生成请求发送到 `/v1` 模型网关鉴权并把结果写入 `assets/generated/<assetId>.<ext>` 与 `.coda.json`。

媒体客户端通过 `MediaTaskTransport` 提交、查询和取消。工作区传输适配器调用本机 `/api/ai/media/*`，由本机服务凭 `aud=codaGateway` 的 SSO Access Token 请求网关，任务记录保存在工作区 `.coda/tasks.json`。提交和恢复在异步预检前登记执行占位，取消共享同一控制器；恢复准备写入失败时保留原状态与结果并释放对应占位。`scope` 只是隔离键，本身不构成身份认证或权限校验。


## 工程位置与跨端接力边界

[选机页](../services/relayBrowser/ui/src/app.vue)独立交付。浏览器登录后通过中继访问电脑的页面和工程。工程保存在本地设备，素材路径和工程清单遵循[跨端交接](./crossDeviceHandoff.md)。

## 独立 Harness 模块

Coda Harness 已独立为前端包 `modules/harness`（`@coda/harness`，仅桌面与按需下载，不进入接力选机页构建）；DSH 兼容层（含 `/api/modules/*` 与 `ModuleRuntime`）已退役，不得恢复。本机 DeepSeek Harness 改经 ACP 内核接入（`crates/codaLocalKernel/src/acp/dsh.rs`，见 [`harnessDshDesign.md`](./harnessDshDesign.md)），与已退役的旧兼容层无关：不恢复 `/api/modules/*`、`ModuleRuntime` 与 `packages/dshHarness`，`dsh` 作为用户自行安装的外部进程经 `/api/harness/acp/*?vendor=dsh` 接入。Harness 在独立页（`/harness`，保留 `/module/*` 重定向）只用外部内核对话，在顶部切换最近工程或通过目录选择器打开并登记本地工程文件夹。以前的 Coda 会话只能查看，经宿主的内置 Agent 组件（`components/agent/index.vue`）与 `/api/agent/*` 读取，见[外部内核设计](./externalKernelDesign.md#41-旧会话)。

打开 Work 工程后，工作区顶部只有「工作台 | 文件」两段切换，工作台内的 Agent 入口只有右上角的 Coda Bot 浮窗，不再内嵌 Harness 覆盖层；在「设置 → 模块」关闭/删除 Harness 时若在 `/harness` 路由则回到 `/coda`。用户在 `/workbench` 打开工程后通过一级入口切到 `/coda` 或 `/harness` 时，已打开的工作区均保留在后台保活（不卸载、不释放租约），直到回到 `/workbench` 或退出工程。模块界面的下载、开关与删除由桌面 Rust 宿主 `crates/codaRuntime/src/routes/workbench.rs`（基于 `coda_core::update::verifyModule`）与 `apps/desktop/ui/src/components/settings/panels/modules.vue` 统一管理。

## 独立 Science 模块

Coda for Science 前端包 `modules/science`（`@coda/science`，`scienceHostVersion = 8`，签名 `kind: "science"`）同样仅用于桌面（源码打包、独立桌面 App 内嵌或经 `CODA_WEB_SCIENCE=installed` 按需下载），**不进入浏览器接力选机页构建**。宿主在 `apps/desktop/ui/src/lib/science.ts` 注入 `ScienceHost`（包含可用模型及账号分组/倍率/视觉/思考档位目录、默认思考强度、内核偏好与 `kernelSwitcher` / `kernelEffort` / `kernelChooser` / `kernelSetup` 等部件、`selectDirectory`、工程租约 `clientId` 与 `pendingDirectory` 跳转目标），安装版由 `moduleBundleInstalled.ts` 同时暴露 `codaScienceHost` 全局桥；主路由为 `/science`（`Missing` / `Installed` 下隐藏入口并重定向回 `/coda`），离开、关闭开关或删除前均经 `registerScienceLeaveGuard` 保存并释放租约（切入 `/science` 时亦先经离开守卫保存并释放后台 `/workbench` 租约）。Coda 对话中的 `openInScience` 卡片（`openScience.ts` / `scienceTaskCard.vue`）及「文献情报员」预设（`botPresetIds` 中的 `"literatureScout"`）严格受 `scienceAvailable` 门控；已安装但关闭界面（`Installed`）时仅保留 `"science"` 折叠工具组的后台纯数据能力。

## 分屏与视口

四个模块包的宿主接口（`WorkbenchHost` / `HarnessHost` / `ScienceHost` / `NewsHost`）都带可选的**分区上下文** `pane`（`@coda/contracts/pane` 的 `PaneContext`：`isActive` 活动分区、`isVisible` 在屏上、`size` / `origin` 分区尺寸与原点、`narrow` 窄分区）。模块分屏或独立窗口时，模块按它排版并限定快捷键（见 [`moduleSplitDesign.md`](./moduleSplitDesign.md) §4.5）；旧宿主没有提供分区上下文时按视口与 `appMode` 判断。

## 本机模式与数据边界

- 本机 HTTP 路径与响应形状保持现有节点调用方式；新请求只传 `modelId`，校验仍在接口边界执行。
- 生成提交不自动重试，查询失败不会重新提交生成。取消仅请求终止，不能承诺上游撤销费用。
- local 配置与工作区继续按单机方式管理；旧 `customProviders`、`mediaProviderConfigs` 和专用供应商目录只在启动时不可逆清理，浏览器入口只保存账号会话与入口设置，工程和素材留在执行设备。
- 桌面本机以 local 模式启动。联网账号、网关与接力服务的访问边界见[生产服务规则](../AGENTS.md#生产部署)。

线上功能限制必须同时作用于后端权限和功能装配；轻量构建应避免加载未启用的重型模块，不能只隐藏菜单。

## 验证边界

使用现有路由生成、类型检查、对应宿主的构建和必要的实际 HTTP/浏览器操作。日常本地测试和桌面落地遵循[本地测试与桌面落地规则](./rules/desktop.md)；需要隔离的配置验证使用独立数据目录和隔离的真实 S3 兼容 Bucket，不新增测试模块、临时测试脚本或模拟供应商，不触发真实付费生成。
