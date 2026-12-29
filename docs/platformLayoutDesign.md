# 工程目录与平台入口

> **立项讨论中。** 目标是让桌面、iOS 和浏览器各有明确的应用入口。本文记录候选目录和分期，现行代码归属见[产品系列](./productFamily.md#5-代码归属)。

## 1. 浏览器里看到的两种页面

根目录的 `dev:web` 启动桌面 Vue 前端，`dev:webWorkbench` 才启动线上入口。两者共用 `apps/desktop/web` 的启动文件，由 Vite 在构建时选择目标。拆分时先看谁提供页面、谁执行操作。[根命令](../package.json) · [构建配置](../apps/desktop/web/vite.config.ts) · [启动入口](../apps/desktop/web/src/main.ts)

| 场景 | 页面来源与执行位置 | 建议归属 |
| --- | --- | --- |
| 桌面窗口 | Tauri 加载随应用交付的界面，Rust 宿主负责本机能力 | `apps/desktop/ui` |
| 浏览器登录、选电脑 | 线上服务托管单独构建的静态入口，处理账号、设置与接力票据 | `apps/web` 和 `services/relayBrowser` |
| 浏览器进入电脑后 | 中继向选中的电脑请求页面和接口。页面在浏览器显示，工程和工具在电脑上运行 | 页面随 `apps/desktop/ui` 交付，转发在 `services/relay` |

修复选机列表，先看[接力弹窗](../apps/desktop/web/src/components/relayDialog.vue)。修复进入电脑后的窗口按钮，先看[平台判断](../apps/desktop/web/src/lib/platform.ts)。`isWeb` 表示线上入口构建，`isCloudRelay` 表示浏览器正在通过接力访问桌面提供的页面。两者使用不同的账号接口和退出路径。[会话处理](../apps/desktop/web/src/lib/webSession.ts) · [中继分发](../apps/relay/src/index.ts)

## 2. 目标目录草案

| 目标位置 | 来源与职责 |
| --- | --- |
| `apps/desktop/shell`、`apps/desktop/ui` | 桌面原生外壳、桌面提供的 Vue 界面。macOS、Windows 和 Linux 共用入口，平台差异由外壳和平台适配层处理 |
| `apps/ios` | iPhone 与 iPad 共用 UIKit 工程，复用 Rust 宿主和生成的 Swift 接口 |
| `apps/web` | 从桌面工程抽出浏览器应用，独立启动、路由和构建。首个使用场景是登录、入口设置和选机 |
| `apps/site` | 官网、下载页面和随站点发布的 Worker |
| `services/` | 浏览器登录与票据服务 `relayBrowser`、中继 `relay` 各有入口。另有 `news`、`workspace`、`feedback`、`telemetry` 四个 Worker，协作空间继续供用户自建 |
| `modules/` | 从 `packages/` 迁入 `workbench`、`harness`、`science`、`news` 四个产品前端包，沿用包名、公开入口、宿主注入和各自的装配方式 |
| `packages/` | 共享契约、Bot 策略、身份、设计资源和跨应用复用的库。按实际调用提取共用界面，通过包的公开入口引用 |
| `crates/` | 本地运行时、产品引擎和内置工具。桌面与 iOS 继续按构建特性装配 |
| `plugins/` | 保留现有独立插件。分批评估节点、扩展、团队、技能及脚手架的迁移，区分插件实现和供多方调用的库 |
| `scripts/`、`deploy/` | 仓库级工具与本地更新服务拟归 `scripts/`。桌面专用装配脚本随外壳维护。`deploy/` 存放用户自部署的基础设施模板 |

以 News 为例，改文章页面去 `modules/news`，改桌面抽屉去 `apps/desktop/ui`，改本机索引去 `crates/codaNews`，改云端聚合去 `services/news`。现有实现见[前端包](../packages/news/readme.md)、[本机引擎](../crates/codaNews/readme.md)和[聚合服务](../apps/news/readme.md)。

## 3. 桌面界面如何减负

建议将桌面界面包从 `@coda/web` 更名为 `@coda/desktop-ui`，给浏览器入口单独的包和构建配置。线上入口装配账号、设置、选机和导航。桌面入口负责窗口、更新、设备屏幕、模块生命周期和接力访问时的能力裁剪。拆分时分别核对入口账号和接力电脑身份。权限由执行端校验，工程留在用户设备上。[模块边界](./moduleBoundaries.md) · [跨端交接](./crossDeviceHandoff.md#4-跨端接力)

以选机为例，两个入口需要复用设备列表时，可把列表展示与选择事件提到共享包。账号请求、票据兑换和跳转由各自的入口接入。浏览器应用可以单独构建和发布，桌面窗口、更新和模块加载代码只随桌面交付。

桌面 `ui/src` 内按实际职责逐步归组。Bot 对话放 `bot/`，设置和设备界面放 `features/`，窗口与通信适配放 `host/`，模块装配放 `moduleHosts/`，通用控件放 `components/`。例如 `moduleHosts/harness/` 集中现有的加载、安装态、源码版与禁用版选择，Harness 页面仍由产品包提供。跨端类型沿用[共享契约](../packages/contracts/readme.md)。

## 4. 分期与验收

| 阶段 | 迁移单元 | 验收重点 |
| --- | --- | --- |
| 平台入口 | 提取浏览器入口，再迁移桌面界面目录。同步工作区、包名引用、开发脚本、Vite 别名、词条扫描和契约校验路径 | 两个入口独立构建。核对桌面启动、设备窗口及浏览器登录、选机、进入电脑、续签、退出和切换账号。线上包排除四个桌面模块 |
| 服务 | 按实施时的接力入口定位登录与票据服务，和中继分别迁移。逐项核对构建根目录、监听路径、路由生成和静态资源定位 | 登录服务能找到页面，原生接力独立可用。迁移协作空间时核对 [Rust 构建脚本](../crates/codaWork/build.rs)是否打入 Worker，缺少源文件会生成返回 503 的兜底实现 |
| 模块 | 逐个迁移产品包及对应的桌面装配文件，更新工作区、[目录查询](./featureMap.ts)和打包路径 | 核对开发加载、按需安装、News 内置和独立 App 裁剪。模块切换、会话、工程占用和关闭流程按[模块规则](./rules/modules.md)验收 |
| 插件与工具 | 按插件类型和构建调用方分批整理，单独迁移本地更新服务 | 核对插件发现、打包、资源定位和更新文件读取。平台与打包改动按[交付细则](./rules/release.md#依赖与平台适配)验证 |

每批以能单独回退的包或入口为单位，同步调用方、目录说明和地图。首次拆分拟用 `dev:desktopUi` 启动桌面界面、`dev:browser` 启动线上入口，旧命令作为兼容入口。先沿用 `build/web` 和 `build/webWorkbench` 两个产物路径，分别核对[桌面构建](../apps/desktop/shell/scripts/build.ts)和[线上托管](./cloudRuntime.md)的消费位置。回退时一并还原该批源路径、配置和调用方。

## 5. 独立 Web 版待讨论

建议先让 `apps/web` 拥有自己的构建入口，把选机放在 `src/relay/`。如果后续 Web 产品和接力入口共用账号、站点与发布周期，选机可以继续作为其中一个页面。如果两者需要独立发布和回退，可将选机入口独立为 `apps/relayPortal`，由 `apps/web` 承载 Web 产品。

另一项产品决策是电脑离线时用户还能做什么。若只需登录、管理入口设置和选择设备，上述接力链路即可覆盖。若还要独立发起对话，需另行确定执行端、会话归属与可用工具。此项立项范围限于工程目录与应用入口。
