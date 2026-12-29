# 工程目录与平台共享

> **立项讨论中。** 维护范围与预留平台见[设备支持](./rules/products.md#设备支持)。本稿规划目录迁移和依赖方向，现行实现按[产品系列](./productFamily.md#5-代码归属)查找。

## 1. 先确定交付对象

Windows、macOS、Linux 共享一个桌面应用工程，iPhone 和 iPad 共享一个原生 iOS 工程。本规划以独立 Web 产品移除后的工程为基线，Web 和 Android 保留目录与设计约定。官网、浏览器接力与客户端分别有自己的交付目标。

一次浏览器接力涉及两个页面来源。登录、入口设置和选机由接力服务提供。进入电脑后，中继从所选电脑转发页面及请求，工程与工具由电脑管理。此时浏览器显示的是随桌面交付的界面。修选机列表看[接力弹窗](../apps/desktop/web/src/components/relayDialog.vue)，修进入电脑后的窗口行为看[平台判断](../apps/desktop/web/src/lib/platform.ts)和[中继分发](../apps/relay/src/index.ts)。

现有 `apps/desktop/web` 的名称同时指向 Vue 技术栈和浏览器构建。`dev:web` 启动桌面界面，`dev:webWorkbench` 选择 `--mode web`。这两个入口还共用[启动文件](../apps/desktop/web/src/main.ts)与[构建配置](../apps/desktop/web/vite.config.ts)。迁移以轻量工作台退役后的接力范围为准。若检出版本仍含 `apps/lite`，先核对[浏览器接力服务](./cloudRuntime.md)对应的代码版本，避免把旧工作台搬回预留目录。

## 2. 目标目录

下表的目标路径随各阶段落地。预留平台只有目录说明，共享包在具体调用方迁入时建立。

| 目标位置 | 代码归属 |
| --- | --- |
| `apps/desktop/shell` | Tauri 组合入口、原生窗口、菜单、系统集成和桌面专用打包。Windows、macOS、Linux 差异由各自适配文件处理 |
| `apps/desktop/ui` | 从 `apps/desktop/web` 迁入桌面 Vue 界面。包括主窗、独立模块窗、设备屏幕以及电脑经接力提供的界面 |
| `apps/ios` | UIKit 界面、系统生命周期、Swift 与 Rust 进程内桥接、签名和导出 |
| `apps/web`、`apps/android` | 未来独立浏览器端和原生 Android 端的预留位置 |
| `apps/site` | 官网、下载页面和随站点一起发布的 Worker |
| `services/relayBrowser`、`services/relay` | 前者随登录和票据服务交付选机页，后者负责设备连接和转发。原生客户端直接连接中继 |
| `services/{news,workspace,feedback,telemetry}` | 独立 Worker，协作空间保留用户自建和本机打包用途 |
| `modules/{workbench,harness,science,news}` | 四个桌面产品前端包，沿用各自包名、公开入口、版本和装配方式 |
| `packages/` | 跨应用的契约、设计资源、Vue 组件、Bot 策略、身份及协议库 |
| `crates/` | Rust 运行时、授权、存储、内核、产品引擎和内置工具 |
| `plugins/` | 独立插件。节点、扩展、团队、技能和脚手架按构建单元评估迁移，共用库归 `packages/` |
| `scripts/`、`deploy/` | 仓库工具与本地更新服务拟归 `scripts/`，用户自部署的基础设施模板归 `deploy/` |

以 News 为例，文章页面归 `modules/news`，桌面抽屉归 `apps/desktop/ui`，iOS 接力页归 `apps/ios`，离线索引归 `crates/codaNews`，云端聚合归 `services/news`。新增入口时沿用同一条查询路径。[模块边界](./moduleBoundaries.md) · [原生 iOS](../apps/ios/readme.md)

## 3. 共享到哪一层

### 3.1 桌面与未来 Web 共用 Vue 表现层

优先复用完整的通用交互，包括控件、消息展示、输入与附件预览。应用负责路由、会话来源、权限反馈和系统动作。组件接收展示数据，向调用方发出操作意图。应用之间通过包名及公开导出复用代码。

| 候选位置 | 迁移起点 | 留给调用方的行为 |
| --- | --- | --- |
| `packages/ui` | [按钮](../apps/desktop/web/src/components/ui/actionButton.vue)、加载图标、菜单和弹窗。沿用 `@coda/tokens`、键盘导航、焦点和减弱动效 | 窗口操作、系统快捷键注册和应用级通知 |
| `packages/botUi` | 对话气泡、输入区、消息列表、工具卡片展示。用现有 Bot 和模块对话的复用需求确定导出粒度 | 选择执行设备、发送与取消、审批请求、读取附件及持久化 |
| `packages/contracts`、`packages/bot` | 现有数据类型、能力描述及宿主无关策略 | Rust 宿主执行业务和授权，界面消费结果 |

例如[消息 Markdown](../apps/desktop/web/src/components/messageMarkdown.vue)目前依赖工程文件、媒体预览、对话作用域和链接打开逻辑。先让渲染层接收文件引用与打开动作，再迁移可复用部分。桌面通过宿主解析路径，接力页面使用执行电脑允许的接口。组件包按子路径导出，避免导入按钮时连带加载编辑器、Markdown 和平台监听器。

### 3.2 iOS 与未来 Android 共用移动业务

移动复用从现有 [MobileHost](../crates/codaRuntime/src/mobile/mod.rs) 延伸。设备选择后的请求分派、会话归属、授权、签名、接力同步、历史合并和流式取消由 Rust 处理。两端共享接口清单、状态语义、资源与交互规范，各自使用原生控件呈现。

- **共享接口**从 [C4 清单和 Schema](../packages/contracts/readme.md) 生成，沿用现有 Rust、TypeScript 和 Swift 输出。Android 实施时从同一份定义生成绑定，设备权限与可用操作以执行端返回值为准。
- **原生适配**由平台接入系统安全存储、手势、导航、键盘、相册、文件选择、系统权限与前后台通知。iOS 现有 [Swift 传输层](../apps/ios/app/transport.swift)和 [Rust 桥](../apps/ios/src/lib.rs)负责通道与资源生命周期。
- **拆分依据**先盘点移动宿主里限定 iOS 的历史恢复、内置工具装配和设备身份。平台差异留在适配处，已有共用逻辑留在 `codaRuntime/mobile`。出现独立编译或实测体积收益后再评估拆 crate。

例如发送一条带照片的消息，系统选图与预览属于原生界面，目标设备、会话、传输、取消与回执归移动宿主。界面切后台或关闭时，平台将生命周期变化传给宿主，恢复后按原会话取得状态。[移动端设计](./iosNativeDesign.md) · [跨端交接](./crossDeviceHandoff.md#4-跨端接力)

### 3.3 桌面内部按功能归组

```text
apps/desktop/ui/src/
├── app/           启动、根布局与路由
├── bot/           桌面 Bot 页面、会话导航和工作区交互
├── features/      设置、内核、设备、远程桌面与更新
├── moduleHosts/   各产品包的装配、加载状态与宿主注入
├── host/          平台判断、窗口、接力、协议与文件接口
├── components/    仅桌面多个功能共用的组件
└── stores/        窗口内跨功能共享的界面状态
```

让页面、局部状态与交互逻辑就近维护。例如 `moduleHosts/harness/` 归拢加载入口、状态、源码版、安装版与禁用版选择，产品页面归 `modules/harness`。模块包经宿主公开接口取得控件与能力，跨模块操作由宿主转接。分屏和多窗口沿用各自实例的导航状态。[模块规则](./rules/modules.md) · [分屏设计](./moduleSplitDesign.md)

## 4. 拆分时保护启动与运行性能

| 观察点 | 实施方式 | 对照方式 |
| --- | --- | --- |
| 桌面冷启动 | 入口按使用场景装配。接力页在首个业务请求前安装会话处理，普通桌面窗口只初始化需要的连接和事件监听 | 同机、同构建档和数据量，比较启动至可交互时间、首屏脚本与样式体积、常驻连接和空闲内存 |
| 按需加载 | 沿用[模块加载去重](../apps/desktop/web/src/lib/moduleBundleInstalled.ts)，保留宿主注入的 Vue 实例，编辑器、媒体与大组件按需载入 | 比较首次打开与再次切换耗时、资源请求和重复依赖，检查分屏与独立窗口的会话及草稿 |
| 长对话与移动接力 | 复用列表可见区渲染、分块读取、取消和有限缓冲。页面退出时释放该页面持有的订阅 | 对照长对话首屏、滚动、流式首帧和多次切换后的内存，核对后台恢复与取消 |
| 平台裁剪 | 沿用 Cargo 特性、Vite 构建档和签名模块包。预留目录在构建链之外 | 逐档比较依赖、安装体积、实际加载的模块和可用能力 |

性能结论来自迁移前后的同场景测量。各端分别记录中位数与尾部耗时、样本数及环境，区分 Rust 宿主就绪和完整界面可操作。发现回退先追踪新增导入、重复初始化和未释放订阅。[既有测量范围](./codaDecouplingPlan.md#累计性能实测)

## 5. 分期与验收

1. **平台占位与入口核对。** 登记维护平台和两处预留目录，核对独立 Web 产品、浏览器接力、官网、桌面 WebView 四类引用。迁移前记录性能基线。
2. **接力与桌面入口。** 先给浏览器接力服务独立的选机页入口，再把桌面界面迁至 `apps/desktop/ui`。建议包名 `@coda/desktop-ui`，开发命令按桌面界面和浏览器接力命名。过渡期保留旧命令语义及 `build/web`、`build/webWorkbench` 消费路径。核对[桌面构建](../apps/desktop/shell/scripts/build.ts)、Vite 别名、[编译插件](../packages/i18n/src/vite.ts)、词条扫描、契约校验和资源目录。覆盖登录、选机、进入电脑、续签、退出、Linux 远控回退及原生接力。
3. **共享组件与移动适配。** 先迁移低依赖控件，再按实际页面拆出对话展示。逐项核对键盘、读屏、主题、输入法与附件。移动端沿现有 iOS 路径核对本机与接力会话、取消和后台恢复。
4. **独立服务与产品模块。** 按单个服务或产品包迁移，同步工作区、[包目录查询](./featureMap.ts)、路由生成、构建根目录、监听路径和资源定位。协作空间核对 [Rust 构建脚本](../crates/codaWork/build.rs)实际嵌入的 Worker。桌面核对开发加载、按需安装、News 内置与独立 App 裁剪。
5. **插件与工具。** 按插件类型和构建调用方整理，分别验证插件发现、打包、资源定位和更新服务。平台与打包脚本改动按[交付细则](./rules/release.md#依赖与平台适配)验证。

每批同步调用方、目录说明与地图，以可独立回退的提交承载入口及其路径变更。回退同时还原该批构建配置、调用方和资源定位。安装标识、用户数据目录、工程清单与已有会话沿用原有约定。
