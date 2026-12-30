# 工程目录与平台共享

> 五阶段目录迁移已合入 `dev`。真实设备接力、在线模块安装、Linux 逐包构建与跨平台更新待验收。维护范围见[设备支持](./rules/products.md#设备支持)。

## 1. 先确定交付对象

Windows、macOS、Linux 共用桌面工程，iPhone 和 iPad 共用原生 iOS 工程。独立 Web 交付媒体画布，Android 处于预留期。官网、接力选机页和桌面界面分别构建。

一次浏览器接力涉及两个页面来源。登录、入口设置和选机由接力服务提供。进入电脑后，中继从所选电脑转发页面及请求，工程与工具由电脑管理。此时浏览器显示的是随桌面交付的界面。修选机列表看[接力选机页](../services/relayBrowser/ui/src/app.vue)，修进入电脑后的窗口行为看[平台判断](../apps/desktop/ui/src/lib/platform.ts)和[中继分发](../services/relay/src/index.ts)。

[桌面入口](../apps/desktop/ui/src/main.ts)和[选机入口](../services/relayBrowser/ui/src/main.ts)各有独立构建配置。桌面窗口按连接场景装配接力身份，选机页管理登录、设置与设备状态。构建命令及兼容入口见[开发指南](./development.md)。

## 2. 目录与交付对象

源码按运行平台和交付单元组织。预留平台只有目录说明，共享包在具体调用方迁入时建立。

| 位置 | 代码归属 |
| --- | --- |
| `apps/desktop/shell` | Tauri 组合入口、原生窗口、菜单、系统集成和桌面专用打包。Windows、macOS、Linux 差异由各自适配文件处理 |
| `apps/desktop/ui` | 桌面 Vue 界面。包括主窗、独立模块窗、设备屏幕以及电脑经接力提供的界面 |
| `apps/ios` | UIKit 界面、系统生命周期、Swift 与 Rust 进程内桥接、签名和导出 |
| [`apps/web`](../apps/web/readme.md) | 浏览器媒体画布和同源服务，独立镜像 |
| `apps/android` | 原生 Android 端的预留位置 |
| `apps/site` | 官网、下载页面和随站点一起发布的 Worker |
| [登录服务](../services/relayBrowser/readme.md)、[接力中继](../services/relay/readme.md) | 前者随登录和票据服务交付选机页，后者负责设备连接和转发。原生客户端直接连接中继 |
| [资讯、协作空间、反馈与统计服务](../services/readme.md) | 独立 Worker，协作空间保留用户自建和本机打包用途 |
| [Work、Harness、Science 和 News](../modules/readme.md) | 四个桌面产品前端包，沿用各自包名、公开入口、版本和装配方式 |
| [`packages/`](../packages/readme.md) | 跨应用的契约、设计资源、Vue 组件、Bot 策略、身份及协议库 |
| [`crates/`](../crates/readme.md) | Rust 运行时、授权、存储、内核、产品引擎和内置工具 |
| [`plugins/`](../plugins/readme.md) | 节点、扩展、团队、技能、插件脚手架和独立 MCP 配置。跨节点共享组件归 [nodeShared](../packages/nodeShared/readme.md) |
| [`scripts/`](../scripts/readme.md)、[`deploy/`](../deploy/readme.md) | 查询、版本管理、插件工作区调度和本地更新服务归 `scripts/`。平台构建与签名随桌面外壳维护，用户自部署模板归 `deploy/` |

以 News 为例，文章页面归 `modules/news`，抽屉挂载与窗口交互归 `apps/desktop/ui`，iOS 接力页归 `apps/ios`，离线索引归 `crates/codaNews`，云端聚合归 `services/news`。新增入口时沿用同一条查询路径。[模块边界](./moduleBoundaries.md) · [原生 iOS](../apps/ios/readme.md)

## 3. 共享到哪一层

### 3.1 桌面与 Web 共用 Vue 表现层

优先复用完整的通用交互，包括控件、消息展示、输入与附件预览。应用负责路由、会话来源、权限反馈和系统动作。组件接收展示数据，向调用方发出操作意图。应用之间通过包名及公开导出复用代码。

| 共享位置 | 已接入的能力 | 留给调用方的行为 |
| --- | --- | --- |
| [`@coda/canvas`](../packages/canvas/readme.md) | 画布、节点卡片、工具栏、媒体参数面板、结构历史、布局和快捷键 | 工程读写、节点和账号接入 |
| [`@coda/ui`](../packages/ui/readme.md) | [按钮](../packages/ui/src/actionButton.vue)、加载图标、菜单和弹窗。沿用 `@coda/tokens`、键盘导航、焦点和减弱动效 | 窗口操作、系统快捷键注册和应用级通知 |
| [`@coda/bot-ui`](../packages/botUi/readme.md) | 气泡切分、引用展开、输入动效、用量、附件、任务卡、生成进度与列表滚动 | 选择执行设备、发送与取消、审批请求、读取附件及持久化 |
| `packages/contracts`、`packages/bot` | 现有数据类型、能力描述及宿主无关策略 | Rust 宿主执行业务和授权，界面消费结果 |

[桌面 Markdown 适配](../apps/desktop/ui/src/components/messageMarkdown.vue)保留工作区文件、媒体预览与链接策略。[对话正文](../packages/botUi/src/messageMarkdown.vue)按块增量渲染，按需创建引用定义解析器，作用域或预览策略改变时重新渲染。接力选机页只导入按钮与提示，节点加载指示器复用同一份 SVG 控件。

### 3.2 iOS 与未来 Android 共用移动业务

移动复用从现有 [MobileHost](../crates/codaRuntime/src/mobile/mod.rs) 延伸。设备选择后的请求分派、会话归属、授权、签名、接力同步、历史合并和流式取消由 Rust 处理。两端共享接口清单、状态语义、资源与交互规范，各自使用原生控件呈现。

- **共享接口**从 [C4 清单和 Schema](../packages/contracts/readme.md) 生成，沿用现有 Rust、TypeScript 和 Swift 输出。Android 实施时从同一份定义生成绑定，设备权限与可用操作以执行端返回值为准。
- **原生适配**由平台接入系统安全存储、手势、导航、键盘、相册、文件选择、系统权限与前后台通知。iOS 现有 [Swift 传输层](../apps/ios/app/transport.swift)和 [Rust 桥](../apps/ios/src/lib.rs)负责通道与资源生命周期。
- **移动宿主**在 [transport.rs](../crates/codaRuntime/src/mobile/transport.rs) 统一校验请求和管理有界响应通道，在 [platform.rs](../crates/codaRuntime/src/mobile/platform.rs) 隔离 iOS 容器恢复、内置工具装配及默认设备名称。

例如发送一条带照片的消息，系统选图与预览属于原生界面，目标设备、会话、传输、取消与回执归移动宿主。界面切后台或关闭时，平台将生命周期变化传给宿主，恢复后按原会话取得状态。[移动端设计](./iosNativeDesign.md) · [跨端交接](./crossDeviceHandoff.md#4-跨端接力)

### 3.3 桌面界面与模块装配

从 [main.ts](../apps/desktop/ui/src/main.ts) 进入 [App.vue](../apps/desktop/ui/src/App.vue)。[路由表](../apps/desktop/ui/src/router/index.ts)负责页面入口，[components](../apps/desktop/ui/src/components/) 存放桌面组件，[stores](../apps/desktop/ui/src/stores/) 维护界面状态，平台和模块适配在 [lib](../apps/desktop/ui/src/lib/)。

以 Harness 为例，按问题查下面几个位置。

| 现象 | 先查 |
| --- | --- |
| 找不到一级入口 | [模块登记](../packages/contracts/src/productModules.ts)、[宿主状态](../apps/desktop/ui/src/lib/harnessState.ts)和[导航栏](../apps/desktop/ui/src/components/bot/modeSwitch.vue) |
| 开发版能打开，安装版加载失败 | [构建档映射](../apps/desktop/ui/vite.config.ts)选择[源码](../apps/desktop/ui/src/lib/harnessSource.ts)、[安装包](../apps/desktop/ui/src/lib/harnessInstalled.ts)或[禁用入口](../apps/desktop/ui/src/lib/harnessUnavailable.ts)。安装包加载共用 [moduleBundleInstalled.ts](../apps/desktop/ui/src/lib/moduleBundleInstalled.ts) |
| 页面能打开，宿主能力不可用 | 对照[装配入口](../apps/desktop/ui/src/lib/harness.ts)与[模块接口](../modules/harness/src/host.ts)，再查 [Harness 前端包](../modules/harness/readme.md) |
| 分屏或独立窗口切换异常 | [分区布局](../apps/desktop/ui/src/lib/moduleLayout.ts)、[窗口交接](../apps/desktop/ui/src/lib/windowHandoff.ts)和[分屏设计](./moduleSplitDesign.md) |

宿主按[模块规则](./rules/modules.md)转接跨模块操作。模块通过注入取得控件和能力。

## 4. 启动与运行性能

| 观察点 | 实施方式 | 对照方式 |
| --- | --- | --- |
| 桌面冷启动 | 入口按使用场景装配。接力页在首个业务请求前安装会话处理，普通桌面窗口只初始化需要的连接和事件监听 | 同机、同构建档和数据量，比较启动至可交互时间、首屏脚本与样式体积、常驻连接和空闲内存 |
| 按需加载 | 沿用[模块加载去重](../apps/desktop/ui/src/lib/moduleBundleInstalled.ts)，保留宿主注入的 Vue 实例，编辑器、媒体与大组件按需载入 | 比较首次打开与再次切换耗时、资源请求和重复依赖，检查分屏与独立窗口的会话及草稿 |
| 长对话与移动接力 | 复用列表可见区渲染、分块读取、取消和有限缓冲。页面退出时释放该页面持有的订阅 | 对照长对话首屏、滚动、流式首帧和多次切换后的内存，核对后台恢复与取消 |
| 平台裁剪 | 沿用 Cargo 特性、Vite 构建档和签名模块包。预留目录在构建链之外 | 逐档比较依赖、安装体积、实际加载的模块和可用能力 |

目录调整的性能影响待同场景测量。各端分别记录中位数与尾部耗时、样本数及环境，区分 Rust 宿主就绪和完整界面可操作。发现回退先追踪新增导入、重复初始化和未释放订阅。[既有测量范围](./codaDecouplingPlan.md#累计性能实测)

## 5. 分期与验收

| 已接入范围 | 需要核对的交付场景 |
| --- | --- |
| 平台应用与预留目录 | [设备支持](./rules/products.md#设备支持)列出的交付目标与实际构建档一致。独立 Web 可构建镜像，Android 仅有目录说明 |
| 桌面界面与接力选机页 | 从登录、选机到进入电脑、续签和断开。检查 Linux 系统浏览器回退与桌面工程租约 |
| 共享组件与移动宿主 | 在 iOS 真机核对前后台切换、输入法、读屏、分块传输取消和长会话性能 |
| 独立服务与四个产品包 | 核对外部构建根与监听路径、[协作空间内嵌资源](../crates/codaWork/build.rs)、[签名包下载和加载](./rules/modules.md#打包与下载)以及独立应用裁剪 |
| 插件与工程工具 | 核对 Linux 逐包执行、插件安装冲突、首次同步和升级保留行为，检查[本地更新服务的旧目录兼容](../scripts/updateServer/readme.md#本地数据目录)及完整签名更新 |

各批改动同步调用方、目录说明和地图，按可独立回退的提交组织。回退同时还原构建配置、调用方和资源定位，沿用已有安装标识、数据目录、工程清单和会话。平台与打包脚本按[交付细则](./rules/release.md#依赖与平台适配)验证。
