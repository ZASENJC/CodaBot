# 开发与扩展指南

[返回 Coda Bot 首页](../README.md) · [文档目录](./readme.md) · [贡献指南](../CONTRIBUTING.md) · [开发规范](../AGENTS.md)

[启动桌面](#本地开发) · [构建 iOS](#原生-ios-构建) · [常用命令](#常用命令) · [发布与更新](#发布与更新链路) · [项目结构](#项目结构)

## 🧩 插件与模型扩展

桌面「设置」里的三个入口对应不同的交付方式。

- **模块**管理 Work、Harness、Science 的下载和开关，以及内置 News 的开关。各产品设置从模块卡片进入。画布快捷键与应用快捷键在「通用 → 快捷键」。
- **插件与 MCP**管理本地插件、节点、扩展、技能、团队与 MCP 连接。设置页可导入零能力的 v2 工具。声明了宿主能力的工具要通过对话中的 `pluginBuilder` 取得主人授权，直接导入返回 403。在线插件市场已关闭。
- **设备与工具**配置设备互联、FFmpeg 和音频转写。独立 Science 应用在这里配置 OCR。

装配边界见[产品模块](../modules/readme.md)，插件运行位置和构建产物见[插件目录](../plugins/readme.md)。

| 扩展类型 | 用途 | 开发入口 |
| --- | --- | --- |
| 节点 | 为工作台增加交互组件、输入输出端口与节点操作。 | [节点脚手架](../plugins/nodeScaffold/readme.md) · [内置节点](../plugins/nodes) |
| 工具 | 内置能力由 Rust 宿主注册。第三方工具通过 v2 插件调用获准的宿主能力。 | [内置工具](../crates/codaRuntime/src/builtinTools/) · [工具脚手架](../plugins/toolScaffold/readme.md) |
| 技能 | 用 `SKILL.md` 和附属资料描述创作流程、方法与操作约定。 | [内置技能](../plugins/skills) |
| 文件扩展 | 为工作区增加可识别的文件格式与打开方式。 | [扩展脚手架](../plugins/extScaffold/readme.md) · [内置扩展](../plugins/ext) |
| 团队 | 组织多成员协作提示词、技能、知识与私有工具，支持 `runTeam` 与 A2A 调用。 | [团队脚手架](../plugins/teamScaffold/readme.md) · [内置团队](../plugins/teams) |

[插件格式与校验](./developerWhitepaper.md#4-内置工具与插件扩展清单及运行规范)按类型区分。自定义工具采用 v2 ESM，节点、扩展和团队采用 v1 清单。技能使用 `SKILL.md` 的元数据。产品模块通过[模块宿主](./rules/modules.md)装配，历史 `module` 插件格式已停用。

排查安装失败时，先看[清单字段](../packages/contracts/src/pluginManifest.ts)、首行插件头和版本号，再核对[内置身份与安装冲突](./developerWhitepaper.md#44-错误码版本保护内置管理与脱敏规则)。节点与扩展的 `web` 是清单兼容值。接力选机页独立构建，进入电脑后使用所选电脑的工作台资源。

节点、工具与文件扩展的配置表单统一使用 `@form-create/element-ui` 的规则；有必填项未填写时，配置按钮会显示红点。工具只接收自身配置，宿主不向工具直接传递完整应用设置。真实外部凭据须经 C1 `secretStore.bind` 存入系统钥匙串而非写入普通配置；配置规则中标记 `sensitive: true`、`props.type === "password"` 或键名匹配敏感凭据（含 `cookie`、`token`、`apiKey`、`password`、`secret` 等）的字段，在对外 MCP、管理操作结果、审批预览与受限只读视图等输出路径中由 `redactSecrets` 脱敏为 `"[REDACTED]"`（本机桌面工作区页与已认证的同账号跨端接力工作区页调用 `GET /api/tools/get` 打开配置弹窗时仍会回填合并配置，仅本地配对受限设备等非主人调用方 `config` 固定返回 `{}`）。

媒体接口包含图片、视频和音频，实际能力由当前在线模型目录与权益共同决定。`packages/providers` 提供在线网关协议与多模态兼容层实现，不是可安装插件体系；桌面端离线自定义供应商在「设置 → 模型供应商」配置，不支持第三方供应商代码插件。技能既可以全局安装，也可以放在当前工作区的 `skill/` 目录，同名时优先使用工作区版本。

需要从外部 Coding 工具操作 Coda Bot 时，在「设置 → 插件与 MCP → MCP 服务」开启服务并复制客户端配置，支持 HTTP 与 stdio 连接。工作台和节点等界面操作需要保持 Coda Bot 窗口或网页打开，详见 [运行时与 MCP 说明](../crates/codaRuntime/readme.md)。

<details>
<summary><strong>通过网页唤起桌面安装插件</strong></summary>

安装桌面客户端后，网页可通过 `coda://install` 请求安装插件（若 `type=tool`，仅支持**零宿主机能力**的 v2 工具插件；声明了非空 `capabilities` 的工具插件会返回 HTTP `403`，须改经对话内 `pluginBuilder` 弹出主人能力授权卡确认安装）。应用会先展示类型、文件名和下载地址，用户确认后再下载与安装。

```ts
const link = new URL("coda://install");
link.searchParams.set("type", "node");
link.searchParams.set("url", "https://example.com/plugins/exampleNode.umd.js");
window.location.href = link.href;
```

| `type` | 文件格式 | 安装位置 |
| --- | --- | --- |
| `node` | `.umd.js` | `data/nodes/` |
| `tool` | `.tool.js` | `data/toolsV2/` |
| `skill` | `SKILL.md`、`.zip`、`.tar`、`.tar.gz`、`.tgz` | `data/skills/<name>/` |
| `ext` | `ext-*.umd.js` | `data/ext/` |
| `agent` | `.agent.zip` | `data/agents/<name>/` |

下载地址须为不含账号密码的 HTTP/HTTPS，文件名来自 URL 路径。同名节点、工具、文件扩展、技能和团队仅在待安装严格 SemVer 版本高于已安装版本时允许直接更新；同版本、降级、现有版本缺失/损坏，或团队存在本地修改/缺少 `.codaInstall.json` 安装记录时均返回 HTTP `409`，覆盖或降级需在开发者选项中使用强制安装。模型供应商不是可安装的插件类型。

普通插件、团队包与技能包最多 20 MB，解压后总大小也受此限制（最多 2000 个条目）。技能包支持 ZIP 和 TAR，须包含带有 `name`、`description`（及可选 `metadata.version`、`metadata.repository`、`metadata.license`）frontmatter 的 `SKILL.md`，附属资源放在其所在目录内。TAR 包使用普通 USTAR 格式，不包含链接及 PAX/GNU 扩展条目。

Windows 安装器负责注册协议；macOS 需要将应用放入 `/Applications` 或 `~/Applications`。普通浏览器开发模式不注册桌面协议。

</details>

<details>
<summary><strong>通过网页在本机 Work 中打开画布</strong></summary>

`coda://canvas?url=<HTTPS 项目包地址>&name=<画布名称>` 请求把一份画布项目包存成本机新工程并在 Work 中打开，[独立 Web 画布](./webCanvasDesign.md#在本地-coda-中打开)用它交接。应用先显示名称、来源网站和保存位置，主人确认后才下载。Work 须已下载并开启画布显示。

两个参数都必填且只能各出现一次，名称至多 200 个字符。地址只接受不含账号密码和 `#` 片段的公网 HTTPS，不跟随重定向。项目包是普通 ZIP，根目录放工作台 JSON，`assets/<节点 ID>/` 放图片、音频和视频，压缩前后各至多 512 MB，须在 30 分钟内下载完。工作台 JSON 只接受[网页画布会产出的节点和字段](../crates/codaRuntime/src/routes/files/webCanvas.rs)，其他文件或字段都会被拒绝。

</details>

---

## 🛠️ 开发与构建

桌面与原生 iOS 都在进程内运行 Rust 宿主。服务和客户端按各自的交付方式构建，目录分工见[工程目录与平台共享](./platformLayoutDesign.md)。

| 层级 | 技术 |
| --- | --- |
| 工作区 | [Bun 工作区](../package.json)管理前端、插件与仓库命令，[Cargo 工作区](../Cargo.toml)管理客户端 Rust 包 |
| 前端 | Vue 3、Vite、TypeScript、Pinia、Element Plus、Vue Flow |
| 独立服务 | 浏览器接力使用 Bun、Express 和 Zod，边缘服务使用 Worker 运行时 |
| 对话内核 | 默认 codacli，桌面 Bot 单聊可选 Codex 或 agy。Harness 与 Science 单聊使用[外部内核](./externalKernelDesign.md)，设备例外见[内核规则](./rules/products.md#内核) |
| 桌面 | Tauri 2、Rust、系统 WebView |
| 3D 与媒体 | Three.js、FFmpeg、内置站点模型协议 |

### 本地开发

先准备 Git、Rust 工具链和根 [package.json](../package.json) 指定的 Bun 版本，再按[平台要求](#桌面构建准备)安装原生依赖。以下命令从新检出启动桌面开发版。

```sh
git clone https://github.com/ZASENJC/CodaBot.git
cd CodaBot
bun install --frozen-lockfile

# 首次开发或修改插件后，构建节点、扩展与团队
bun run dev:plugins

# 打开 Tauri 开发窗口
bun run dev
```

`bun run dev`、`bun run dev:server` 和 `bun run dev:desktop` 共用 `apps/desktop/shell/scripts/dev.ts`：Vite 提供前端热更新，Rust 宿主经 `cargo run` 从源码启动（单 Rust 宿主）。

开发数据默认位于当前工作树的 `.tauriDev/`，可用 `CODA_DEV_ROOT` 切换。宿主从 `build/{nodes,ext,agents}/` 读取内置插件产物，从 `plugins/skills/` 同步内置技能。自定义 v2 工具插件安装在 `<data>/toolsV2/`。

### 按功能继续开发

| 改动 | 相关实现与边界 |
| --- | --- |
| Work 首页、文件与画布 | [工作台前端包](../modules/workbench/readme.md)管理界面和编辑操作。[工程清单与占用](./rules/storage.md#工程清单与工程位置)限定文件位置与接管条件 |
| 节点与模型调用 | [节点脚手架](../plugins/nodeScaffold/readme.md)通过宿主调用[生成适配](../apps/desktop/ui/src/lib/workbenchAi.ts)。图片尺寸、比例和媒体类型由[媒体契约](../packages/media/readme.md)约束 |
| 音频转写 | [转写接口](../packages/asr/readme.md)使用执行设备配置的系统引擎或 Whisper。引擎和模型由本机另行准备 |
| 登录、接力与换机 | [浏览器接力](./cloudRuntime.md)说明选机与票据，[跨端交接](./crossDeviceHandoff.md)说明请求如何到达选定电脑 |

### 本地测试与桌面落地

实机走查、构建安装和清理按[桌面细则](./rules/desktop.md)执行。开发副本使用独立数据目录。账号、网关、浏览器接力与官网遵循[生产服务边界](../AGENTS.md#生产部署)。

### 跨平台开发与 Windows 验证

硬性约定见[跨平台、分支与桌面发布](./rules/release.md)。日常开发在 macOS 上进行，Windows、Linux 和原生 iOS 与之共用 `dev` 一条主线：差异写进平台适配层，由 Windows 测试机验证，不靠分支同步。

改动涉及平台分支、`native/`、`installer/`、打包脚本或新依赖时，在 Windows 测试机检出同一提交，依次运行：

```powershell
bun install --frozen-lockfile
bun run typecheck
bun run build:desktop
```

构建前配置桌面服务地址。 `CODA_DESKTOP_ACCOUNT_ORIGIN`、`CODA_DESKTOP_GATEWAY_ORIGIN` 和 `CODA_DESKTOP_WORKBENCH_ORIGIN` 分别指向账号、模型网关和接力登录服务。取值与本地安装要求见[桌面细则](./rules/desktop.md#构建安装与清理)。

需要验证安装包时再运行 `bun run package:desktop`。编译与打包通过不等于安装、启动和更新已验证；结果按实际情况报告。

根 `appVersion.ts` 解析版本（`appVersion` 环境变量优先，默认取根 `package.json` 的 `version`）；`apps/desktop/shell/tauri.conf.json` 定义应用名与 bundle ID，`apps/desktop/shell/scripts/desktopConfig.ts` 汇总桌面构建配置。系统包名见[交付细则](./rules/release.md#构建与版本)。构建、签名和验收均按安装目标确定身份。桌面更新只读写 `stable-<平台>-<架构>-tauri-*`（独立 App 为 `stable-<product>-<平台>-<架构>-tauri-*`）；Electrobun 用户需手动安装 Tauri 版。

### 原生 iOS 构建

原生工程位于 [apps/ios](../apps/ios/readme.md)。从仓库根目录运行，外置 Xcode 可用 `DEVELOPER_DIR` 指向其开发者目录。模拟器使用 Xcode 的本地签名，确保系统能识别应用的钥匙串身份。实际设备安装须使用合法的 Apple 签名和描述文件。

| 目标 | 入口与参数 |
| --- | --- |
| 本地产物 | `bun run build:ios` 或 `cargo run --locked -p coda-ios --bin iosRelease --`。缺省 `CODA_IOS_MODE=unsigned`，生成不可直接安装的真机应用 |
| 联合构建 | 在选择 `macArm64` 的 Coda Bot `selfBuild.ts` 命令中追加 `--ios` 或设置 `CODA_SELF_BUILD_IOS=1`。独立桌面产品不触发 iOS |
| 签名归档 | 设置 `CODA_IOS_MODE=archive`、`IOS_DEVELOPMENT_TEAM`，使用本机已有的证书和签名配置 |
| 本地导出 | 设置 `CODA_IOS_MODE=export` 并提供同一团队以及 `IOS_EXPORT_OPTIONS_PLIST`。仅接受本机导出，禁用上传符号和自动改版本 |

输出默认在 `build/ios/outputs/<version>/`。可通过 `CODA_IOS_BUILD_DIR` 选择独立的构建目录。已有同类产物不会覆盖。独立 Cargo 缓存可通过 `CARGO_TARGET_DIR` 指定，联合构建使用 `CODA_IOS_CARGO_TARGET_DIR`。

[app.xcconfig](../apps/ios/app.xcconfig) 中的 `MARKETING_VERSION` 和 `CURRENT_PROJECT_VERSION` 分别控制 iOS 商店版本与构建号。同版再次提交 TestFlight 时递增构建号。设置页显示 iOS 版本。Rust 宿主和统一更新说明使用 `codaVersion`，取自 `appVersion` 或根版本，默认输出目录也按该版本划分。

Xcode 可从已忽略的 `apps/ios/xcuserdata/signing.xcconfig` 读取本机的 `IOS_DEVELOPMENT_TEAM`。命令行签名通过同名环境变量指定团队。iOS 不进入桌面发布清单或上传任务。联合构建原有平台的发布行为仍遵守现有发布参数。

### 常用命令

以下命令在仓库根目录执行：

| 命令 | 用途 |
| --- | --- |
| `bun run map 文档保存` | 从操作名称查前后端入口与验证场景，更多用法见[功能地图](./featureMap.md)。 |
| `bun run map --tools`、`bun run map --routes /api/harness/acp` | 分别查插件注册位置和接口来源。清单包含可选能力，实际可用性取决于产品和运行环境。 |
| `bun run dev:desktopUi`（兼容 `dev:web`） | 单独启动桌面界面。 |
| `bun run build:desktopUi` | 构建桌面界面到 `build/web/`。 |
| `bun run dev`、`bun run dev:server`、`bun run dev:desktop` | 启动 Vite 与源码运行的 Tauri 单 Rust 宿主。 |
| `bun run --cwd apps/web build`、`bun run --cwd apps/web start` | 构建[独立 Web 画布](../apps/web/readme.md)到 `build/webCanvas/`，按同源服务配置启动。 |
| `bun run dev:relayUi`（兼容 `dev:webWorkbench`） | 启动接力选机页。使用 Vite 输出的实际 Origin 配置登录回调。 |
| `bun run dev:relayBrowser` | 启动浏览器接力登录服务，默认监听 `3000`。 |
| `bun run dev:plugins` | 构建节点、扩展、团队的开发产物。 |
| `bun run build`、`bun run build:desktop` | 组装当前平台的 Tauri 应用；macOS 同时生成 DMG。 |
| `bun run build:relayUi`（兼容 `build:webWorkbench`） | 构建浏览器接力页面到 `build/webWorkbench/`。 |
| `bun run build:relayBrowser` | 构建浏览器接力服务到 `build/relayBrowser/`。 |
| `bun run build:nodes` | 构建节点到 `build/nodes/`，不写入 `data/nodes/`。 |
| `bun run build:ext` | 构建文件扩展到 `build/ext/`。 |
| `bun run create:ext <名称>` | 在 `plugins/ext/` 生成[文件扩展骨架](../plugins/extScaffold/readme.md)。 |
| `bun run build:teams` | 构建团队到 `build/agents/`。 |
| `bun run package`、`bun run package:desktop` | 经桌面包 `scripts/release.ts --packageOnly` 生成当前平台安装包。 |
| `bun run version [阶段\|版本]` | 查看或推进版本号（`dev` / `alpha` / `beta` / `rc` / `stable` / `patch` / `minor` / `major`）。标签由发布流程创建。 |
| `bun run release:desktop <版本号> --auto` | 生成当前平台安装包、完整更新包，并在存在上一版时生成 patch。 |
| `bun run typecheck` | 单独执行各工作区的类型检查。 |
| `bun run --cwd packages/i18n extract` | 手动抽取中文源文案和来源索引，不生成其他语言的译文。 |

`bun run typecheck` 运行工作区中已有的类型检查脚本。纯 Worker 中继单独按[中继说明](../services/relay/readme.md#开发与配置)生成类型并检查。Rust 的全仓命令与平台例外见 [crate 目录](../crates/readme.md#常用检查命令)。

构建与类型检查分别执行。Linux 下的工作区命令用 `--cwd` 逐包运行，避开 `--filter` 匹配小驼峰目录时的兼容问题。只有含 `package.json` 的插件目录会参与构建。

音频工作台前端采用标准 Vue 3 + Web Audio 实时试听，导出、变速变调与格式转换统一交由宿主 FFmpeg 执行，不再需要单独编译 WASM。日文歌词词典从源码的 `packages/music/assets/lyrics/` 加载；桌面宿主将 `CODA_LYRICS_ROOT` 指向随包的 `app/lyrics/`。词典加载失败可重试，依赖词典的处理需等资源就绪。

音频工具写回工作区前会校验文件签名，并使用 FFprobe 验证容器和音频流；FFmpeg/FFprobe 缺失时沿用安装引导，不自动安装或重试，工具不可用时不会写入结果。真实桌面 GUI 全流程仍需单独验收。

新增或修改桌面原生路由按[开发者规则与架构白皮书](./developerWhitepaper.md)第 2.5 节在 `crates/codaRuntime/src/routes/mod.rs` 登记并同步 `packages/contracts/frontendApi.json`；`services/relayBrowser` 路由变更后执行 `bun run --cwd services/relayBrowser routes`。

### 多语言维护

语言字典与翻译运行时集中在 [`packages/i18n`](../packages/i18n/readme.md)。Vue 界面中的明确展示位置由 Vite 插件在编译时转换，业务源码可继续使用中文；动态文案使用 `t` / `msg` 标签模板。服务端使用请求语言上下文，避免并发请求之间串语言。

修改中文文案后，手动执行上面的 `extract` 命令，再补齐 `packages/i18n/src/locales/` 中各语言的同名键，保留占位符。开发启动和构建不会自动抽取，也不会自动生成译文。翻译仅用于显示，不改变用户数据、模型正文或业务判断值；内部模型协议、tools、nodes、节点脚手架子包及安装器不在翻译范围内。具体用法、语言回退规则和验证记录见[多语言维护说明](../packages/i18n/readme.md)。

### 页面请求与文件访问

桌面与 iOS 的来源与工作区守卫统一在 `crates/codaRuntime/src/routes/guard.rs`（`guard::appRequest`、`guard::devicePolicy`）与 `routes/workspace.rs`（`resolveWorkspace`），页面请求须带 `x-coda-workspace: 1`；同源下载拦截见 `apps/desktop/ui/src/lib/saveFile.ts`。

### 浏览器接力

[登录与票据服务](../services/relayBrowser/readme.md)和选机页分别启动。开发时按[浏览器接力配置](./cloudRuntime.md#开发与构建)对齐页面 Origin、服务端口与 OIDC 回调地址。进入电脑后，页面、工程和模型请求由所选电脑提供。

### 桌面构建准备

桌面构建目标为 Windows x64、macOS arm64、Linux x64。准备 Rust 工具链；Windows 使用 MSVC C++ 工具与 WebView2，macOS 系统音频助手需要 macOS 26 SDK，Linux 需要 GTK 与 WebKitGTK 4.1。按[桌面细则](./rules/desktop.md#构建安装与清理)配置 Origin 后，从仓库根目录执行 `bun run build:desktop` 或 `bun run package`。

macOS 原生助手需要 macOS 26 SDK。打包时的最低系统版本来自 [tauri.conf.json](../apps/desktop/shell/tauri.conf.json)。本地签名身份、钥匙串访问和公证范围见[桌面外壳](../apps/desktop/shell/readme.md#开发构建与更新)。

Linux 本机 `package:desktop` 通过 `CODA_LINUX_PACKAGE_FORMATS` 选择以逗号分隔的 deb、rpm、flatpak，发布快照要求三种格式齐备。配置 Linux 包签名时，自构建在编译结束后通过单独的断网容器生成签名 RPM 和 Flatpak。复用快照时核对签名配置与两个文件的摘要，签名记录只保留在构建目录。

Release 构建沿用优化等级，仅为 `coda-runtime` 开启增量编译。Windows 桌面打包使用 64 个代码生成单元，其他平台沿用编译器默认值。复用同一个 Cargo 目标目录可以保留上次编译结果。切换工具链、目标或特性集会影响复用。设置 `CARGO_INCREMENTAL=0` 可关闭增量编译并恢复默认分区，自构建把该选项传给目标平台。参见 [Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html)。

### 版本号

[版本来源](../appVersion.ts)优先读取 `appVersion`，默认使用根清单的 `version`。在根目录执行 `bun run version` 查看当前值和阶段。进入公测前核对[Beta 功能冻结要求](./rules/release.md#构建与版本)。变更版本前核对[分支与标签保护](./rules/release.md#分支与立项)。

| 阶段 | 格式 | 版本命令参数 |
| --- | --- | --- |
| 开发 | `0.Y.Z` 或 `X.Y.Z-dev.N` | `dev` |
| 内测、公测 | `X.Y.Z-alpha.N`、`X.Y.Z-beta.N` | `alpha`、`beta` |
| 候选 | `X.Y.Z-rc.N` | `rc` |
| 正式 | 主版本至少为 1 的 `X.Y.Z` | `stable` |

开启下一版本周期时，可执行 `bun run version patch`、`bun run version minor` 或 `bun run version major`（`0.x.y` 周期默认直接递增无后缀的 `0.Y.Z` 开发版，进入 `1.0.0` 及以上默认进入 `-dev.1`，也可追加 `stable` 等阶段名如 `bun run version major stable`）。

## 发布与更新链路

Tauri 安装后更新自己时，Rust 安装助手由安装位置识别平台，核对来源、签名、版本及原始 tar，再于同卷准备新版。套用只交换 `.app`（macOS）或受管安装根下的 `app`（Windows、Linux）；不换 `data`、用户目录或 WebView 数据。Linux 系统软件包只给原格式手动覆盖。私有管道的 `ready` 并非换包授权：先响应 apply、停妥本机服务，再送 `commit`，收到 `armed` 并核对同一次批准才真正退出。若交接失败，取消并在原进程恢复原服务；无法确认后代退出时不重启第二份。只有新版首次可信主窗口的 `confirm ready` 成功后才清备份；新版早退或未确认时，先等待真正退出，再换回并启动旧版。Windows 使用同卷暂存备份，不提供断电自动恢复。

Tauri 沿用已有信任公钥与平面目录，只读写 `stable-<平台>-<架构>-tauri-update.json`、同前缀的签名、完整包与补丁。Rust 下载器逐项验 Ed25519 声明与本机身份，核对未压缩 tar 摘要、内部 `version.json` 及对应布局的必需文件。Tauri 完整包的压缩、未压缩大小均不得超过 1 GiB；差分只用同平台原始 tar，最多八跳，旧文件超过 384 MiB 或差分无法还原时改取同一已签目标的完整包。一般来源的重定向不得跨 origin，唯一例外是构建时明确列出的 GitHub `releases/latest/download` 备源交给 `https://release-assets.githubusercontent.com`。工作台不走 GitHub。这些原语不代表旧安装换装或正式发布已验收。

归档内 `version.json`、清单与布局 2 签名载荷共用 `layoutVersion`（缺省或 1 是旧版带 Bun 的 sidecar 布局，2 是单 Rust 宿主布局，显式 `null` 与其余值拒绝）决定必需文件。1 验非空的 `app/sidecar.js` 与更新助手；2 验真实宿主（macOS 为 `Contents/MacOS/coda-desktop`，其他平台为 `bin/launcher[.exe]`）、更新助手、`app/web/index.html`（macOS 另验 `Contents/Info.plist`），宿主与助手在 Unix 还须带可执行位，不能以空 JS 占位。内置策略编译进宿主可执行文件，不是独立文件，由 tar 摘要与平台签名覆盖。下载后的归档扫描（含差分重建后的完整 tar，并拒绝越界或非 Normal 路径与 Windows 大小写重复）与安装助手解包后的目录检查共用 `crates/codaCore/src/updateLayout.rs` 的同一份表，`signUpdate.ts`、`release.ts`、`smokeLaunch.ts` 经 `releaseShared.ts` 的 `layoutFiles` 对应（只验存在）。布局 2 签名载荷显式写入 `layoutVersion: 2`，跨布局在检查与安装期一律拦截且跳过跨布局差分补丁；发布切换到布局 2 时发布说明自动附上大版本破坏性更新、建议先卸载旧版再重装，以及 `pi` 切换至 `codacli` 内核与历史对话迁移（自动无损转换与「设置 → 关于 → 开发者选项 → 转换旧会话」一键批量转换）说明。现行打包脚本只产出布局 2（单 Rust 宿主，不含 Bun）。

使用已保留的快照做离线签名预演，执行 `bun apps/desktop/shell/scripts/publishRelease.ts <版本> <平台> --dryRun <尚不存在的本机目录>`。预演用一次性 Ed25519 密钥，或用 `--previewKey <隔离测试私钥文件>` 指定非官方测试密钥；不需要发布凭据，不连 GitHub、R2、工作台更新源或说明服务。`desktop/` 可供本机 `scripts/updateServer` 的 `createApp()` 读取，`release/` 包含选定安装包及 `SHA256SUMS`，`publicKey.txt` 是隔离用的公钥。来源快照与其正式签名不变。预演不验证远端版本闸门、签名凭据或公开 Release，也不取代原生启动检查。旧快照搭配的工作台重新从目前工作树构建，不重现历史工作台字节。指定的预演私钥不能对应内置公钥或目前设置的发布公钥（含轮换中的公钥）。

正式交付遵循[分支与立项](./rules/release.md#分支与立项)、[自部署发布](./rules/release.md#自部署发布)和[发布说明与贡献者](./rules/release.md#发布说明与贡献者)。[PR 来源检查](../.github/workflows/pr.yml)与维护者执行的跨平台启动检查各自独立。

| 核对内容 | 代码入口 |
| --- | --- |
| 版本、目标产品与平台 | [版本命令](../scripts/workspace/version.ts) · [构建档](../apps/desktop/shell/scripts/desktopConfig.ts) |
| 打包、资源装配与签名 | [平台打包](../apps/desktop/shell/scripts/packageTauri.ts) · [资源装配](../apps/desktop/shell/scripts/stage.ts) · [更新签名](../apps/desktop/shell/scripts/signUpdate.ts) |
| 构建与启动验证 | [构建入口](../apps/desktop/shell/scripts/selfBuild.ts) · [平台作业](../apps/desktop/shell/scripts/remoteJob.ts) · [启动检查](../apps/desktop/shell/scripts/smokeLaunch.ts) |
| 发布清单与说明 | [发布入口](../apps/desktop/shell/scripts/shipRelease.ts) · [清单](../apps/desktop/shell/scripts/publishRelease.ts) · [发布说明](../apps/desktop/shell/scripts/releaseNotes.ts) |

### 已有凭据与升级兼容

桌面账号 SSO 凭据与离线供应商 API Key 存在 OS 钥匙串，数据目录只在 `data/account/vaultState<hash>.json`、`data/offlineProviders/vaultState.json` 保存非机密 metadata 与 opaque handle。旧版（Electrobun 与独立 Server）加密在 `data/account/state*.json`、`data/offlineProviders/state.json` 的记录由 `crates/codaCore/src/desktopAccount/migration.rs` 与 `crates/codaCore/src/offlineProviders.rs` 一次性迁入钥匙串（迁移前备份为 `.preVaultBackup.*`；离线供应商旧 `state.json` / `key` 保留至用户明确同意清理；桌面账号在首次刷新令牌轮换、登出或覆盖登录后，以原 `account/key` 把旧活动 `state<hash>.json` 重置为合法加密的 `{"version":1}`，防止降回旧版重放已失效令牌）。更新不会替换数据目录，新版直接读旧版写下的记录。上次发版到本次发版之间，若改动了下面任一项，发版前必须处理：

- `crates/codaCore/src/desktopAccount*` 与 `offlineProviders.rs`中 `vaultState` 的持久化结构。
- `clientId`、受众名、所需 scope、租户标识等写进记录的常量。

两处的 `vaultStateVersion` 目前都是 `1`，读到版本不符的记录一律报错且不改动文件（账号为 `VAULT_STATE_INCOMPATIBLE`；离线供应商来自更新版本时为 `VAULT_STATE_VERSION_UNSUPPORTED`，其余为 `VAULT_STATE_INVALID`），没有自动的版本转换链。改动结构时须递增版本并在同一处补上“旧版本 → 新版本”的转换（只新增可选字段则不需要），发版说明里写明是否需要重新登录。

### 各平台产物

桌面目标、安装包命名与快照目录见 [releaseShared.ts](../apps/desktop/shell/scripts/releaseShared.ts)。下表列出 Coda Bot 主产品。独立应用使用带产品段的更新前缀，按[独立应用构建档](./productFamily.md#76-m6独立-app)区分。

| 平台 | GitHub Release 安装包 | R2 主更新源自动更新文件 |
| --- | --- | --- |
| Windows x64 | `coda-<版本号>-Setup.exe` | `stable-win-x64-tauri-*` |
| macOS Apple Silicon | `macos-arm64-CodaBot.dmg` | `stable-macos-arm64-tauri-*` |
| Linux x64 | `coda-<版本号>-linux-x64.deb`、`.rpm`、`.flatpak`（三种格式必须齐全，均加入 `SHA256SUMS`） | `stable-linux-x64-tauri-*`（三种格式共用） |
| 跨平台签名包 | — | `workbench-<版本号>.{js,css,sig.json}`、`harness-<版本号>.{js,css,sig.json}`、`science-<版本号>.{js,css,sig.json}` |

[官网下载页](../apps/site/readme.md)按平台清单列出可下载的安装包。

各平台包含按版本和构建标识命名的完整更新包 `<平台前缀>-<版本>-<hash>.tar.zst`、更新清单 `*-update.json`、更新签名 `*-update.sig.json`，以及**主更新源上一版 → 当前版本**的 `<平台前缀>-<旧 hash>.patch`。首次发布找不到该平台清单（HTTP 404）时只生成安装包和完整更新包；其他网络错误、无效清单或缺失 patch 会中止构建。版本号必须高于更新源中的上一版。

### 更新源与签名

Rust 核心 `crates/codaCore/src/update.rs` 提供 `verifyRelease` 与通用 `ModuleSpec::verify` / `verifyModule`，使用 `apps/desktop/shell/updateKeys.json` 的官方公钥。前者与本机平台、架构、渠道与版本比对，再由 `verifyTar` 验未压缩 tar；后者由各模块业务规格（如 `coda_work::workbenchSpec`、`coda_harness::harnessSpec`）提供 `kind` 与 `expectedHostVersion`，要求相同版本与宿主接口，两个文件均通过 `verifyFiles` 才能启用。这是验证原语，不会自行下载或启动安装器。

更新源保留平台清单及分离签名。新清单在 `signedRelease` 内嵌同一份 Ed25519 签名信封，旧清单缺此字段才另读 `*-update.sig.json`。Rust 按应用标识、渠道、平台、架构、版本、布局和构建标识核对目标，下载后与换装前校验未压缩 tar 的 SHA-256。完整归档按构建区分，兼容读取旧固定文件名。

独立签名的 `transfer` 与目标构建及 tar 摘要绑定，仅用于选择传输方式。最多累计八跳，差分总大小超过完整包的 80% 或找不到本机基线时直接下载完整包。没有有效大小信息时沿用原有的最多八跳策略。新版确认成功后按同一产品、渠道及布局整理比回退基线更早的已签缓存，保留待安装归档与未确认事务。

发布前可将模块和远端助手预构建到独立暂存目录，签名阶段按同一提交、版本、协议和内容摘要复核。公开完成条件包括所选平台的安装包、GitHub 摘要与校验和、主源清单与签名、归档大小以及适用模块的签名和文件大小。相同版本已公开的同名安装包不能用不同内容覆盖。

构建时通过以下环境变量写入客户端，未设置的源在客户端不可用：

| 变量 | 说明 |
| --- | --- |
| `CODA_DESKTOP_UPDATE_URL` | 主更新源目录，打包默认 `https://dl.codabot.app/desktop`；显式空字符串关闭内置更新源。仍需配置可信签名公钥后才能验证并安装更新，不降低签名校验。也是发布时读取上一版、生成补丁的基线。 |
| `CODA_DESKTOP_UPDATE_GITHUB_URL` | GitHub 备源，例如 `https://github.com/<公开发布仓库>/releases/latest/download`；其发布页也是“更新失败”提示里的下载页。 |
| `CODA_DESKTOP_UPDATE_PUBLIC_KEYS` | 可信公钥（Ed25519 原始公钥的 Base64URL），多把用英文逗号分隔，用于轮换；使用默认主更新源 `https://dl.codabot.app/desktop` 时打包默认写入官方发布公钥，显式空字符串或切换自定义更新源时不带入默认公钥。 |

客户端在“设置 → 关于”可选自动、主源、GitHub 或已保存的自定义源。自动模式按主源、GitHub 的顺序检查。差分失败时取同源完整包，换源时要求版本、构建标识和 tar 摘要一致。传输和压缩流错误可尝试下一源，磁盘写入失败时停止。按需模块和远端助手使用主源或显式选择的自定义源。上次安装失败后仍可检查其他构建，保留完整安装入口。

### 系统包名切换

桌面按 [平台与产品](./rules/release.md#构建与版本) 确定身份，iOS 保留原有包名。旧桌面身份与新身份不互相升级。首次发布时先核对同产品、同平台的旧版本号，跳过跨身份补丁，只生成完整归档。后续同身份更新仍使用原更新前缀与公钥。

从旧包名切换时先退出旧程序，保留工程与用户数据，卸载后安装新包。Windows 不勾选删除用户数据。Linux 的 DEB、RPM、Flatpak 和桌面入口使用新标识，下载文件仍采用版本化文件名。包名变化可能使系统重新请求访问授权或要求重新登录。

Flatpak 会为新标识分配独立沙箱。Coda Bot 用户保留旧应用数据，退出两个版本，在新版首次启动前，将主目录下的 `.var/app/app.codabot.Coda/data/coda-bot` 复制到 `.var/app/app.codabot.linux/data/coda-bot`。若目标已存在，先备份两处数据，避免覆盖。独立产品按各自的发布说明操作。新应用不会自动读取旧沙箱。

### 平台签名配置

客户端的更新验签、Windows Authenticode 和 macOS 代码签名各有独立用途。验证更新时按[更新规则](./rules/release.md#更新链路)核对信任根与产品身份。

- [Windows 签名](../apps/desktop/shell/scripts/windowsSigning.ts)覆盖桌面程序与安装包。本地可构建未签名的测试包，正式发布包含 Windows 时须提供签名材料。配置 `CODA_WINDOWS_TIMESTAMP_URL` 后，新签名还需取得时间戳。覆盖安装先同卷解压并检查启动资源，再交换应用目录，切换失败时尝试恢复原程序。
- [macOS 打包](../apps/desktop/shell/scripts/packageTauri.ts)使用下列构建变量控制签名和公证。平台凭据由构建环境提供。


| 环境变量 | 内容 |
| --- | --- |
| `macCodesign` | `selfBuild.ts` 的 Mac 目标启用正式模式。手动打包时设为 `1` 可启用相同流程。普通开发构建默认不公证。 |
| `CODA_MAC_SIGNING_TEAM` | 指定钥匙串中的 Developer ID Application 所属团队。 |
| `APPLE_SIGNING_IDENTITY` | 可指定证书完整名称或指纹。正式模式要求团队或指定身份唯一匹配有效的 Developer ID Application。 |
| `CODA_MAC_NOTARY_PROFILE` | 通过 `xcrun notarytool store-credentials` 保存的钥匙串配置名称。App 专用密码只输入 Apple 的交互提示。 |
| `APPLE_API_KEY`、`APPLE_API_ISSUER`、`APPLE_API_KEY_PATH` | 没有钥匙串配置时使用 App Store Connect 团队 API 密钥的标识、签发者和私钥文件路径。 |

正式构建在编译前选择开发者身份证书。原生辅助程序、应用和 DMG 从内向外签名。打包脚本提交最终 DMG，确认 Apple 接受后分别给用于自动更新的应用副本和网站下载的 DMG 附票并验证。签名、公证或附票失败会中止该平台的打包。配置与凭据留在构建环境。参见 [Apple 证书](https://developer.apple.com/help/account/certificates/create-developer-id-certificates/)与[分发打包说明](https://developer.apple.com/documentation/xcode/packaging-mac-software-for-distribution)。

`selfBuild.ts --skipPublish` 跳过公开发布，选择 Mac 目标仍会将 DMG 提交给 Apple 公证。仅本机打包可用未启用正式签名的 `bun run package:desktop`。

### 本地更新服务与资源同步

[本地更新服务](../scripts/updateServer/readme.md)默认在本机回环地址提供静态下载。源码启动、单文件构建和发布器共用[目录选择逻辑](../scripts/updateServer/src/storage.ts)。旧检出中已有文件时，先核对[下载目录与快照的归属](../scripts/updateServer/readme.md#本地数据目录)。

| 操作 | 在仓库根目录运行 | 产物或作用 |
| --- | --- | --- |
| 运行下载服务 | `bun run start:updateServer` | 提供平铺文件的 GET 和 HEAD |
| 构建单文件服务 | `bun run --cwd scripts/updateServer build` | `scripts/updateServer/build/index.js` |
| 生成本地发布快照 | `bun run release:desktop <版本号> --auto` | 生成当前平台安装包与更新归档，有可用基线时生成差分 |
| 签署更新清单 | `bun run sign:update <快照目录>` | 用配置的签名密钥校验归档，写入同前缀的签名文件 |
| 登记本地更新 | `bun run publish:update <快照目录>` | 在本地服务下保存版本快照并更新下载目录 |

本机联调时，构建前把 `CODA_DESKTOP_UPDATE_URL` 设为本机更新服务地址，并用测试密钥的公钥设置 `CODA_DESKTOP_UPDATE_PUBLIC_KEYS`；`publish:update` 要求目录内有签名文件。

快照按平台与版本存放，例如 `build/desktop/releases/macArm64/2.0.1`。所有 release 模式都会生成安装包；`--auto` 自动判断基线，不带选项要求已有上一版，`--initial` 跳过基线检查且不生成 patch。同一平台、架构和版本不能重复生成快照。普通 `build:desktop`、`package:desktop` 不访问更新服务器。

应用版本在关于页、更新说明和更新状态中标注为“内测开发版”；版本号和更新渠道仍用于构建识别及更新检查。桌面端启动就绪后静默检查一次更新，并在运行期间每 30 分钟及唤醒聚焦、网络恢复时按节流静默复查；检查到可应用内更新的新版后在后台静默下载并校验（失败不提示，等下一轮复查再试），后端检查失败时保留已下载就绪待重启包及静默模式下的既有版本信息，避免断网冲掉就绪状态，同时允许跨版本继续拉取更新的远端发布。下载中（点击下载更新或后台自动下载进行中）更新弹窗底部主按钮切换为下载进度条（`codaUpdate` 通过 HTTP `Content-Length` 上报总字节，未知总量或解压校验阶段展示不定进度）；弹窗头部左上角提供手动刷新按钮，用户从左下角更新入口或「设置 → 关于」主动打开更新面板时也会主动向远端查询一次最新版（下载或安装进行中时改为展示实时进度）。下载就绪后，用户回到主页（Coda Bot 为 `/coda` 且后台没有工作台，独立 App 为自身主路由）、窗口可见且没有 Coda 在回复时，自动弹出一次“更新已准备完成”（同一构建每次运行只弹一次），展示该版本的更新说明，并说明对话记录、工程和设置会原样保留、暂不重启时完全退出后再次打开通常会自动完成更新；可选“稍后”或“重启并更新”，Coda 正在回复时暂不能重启（重启会停止进行中的回复）。暂不重启就完全退出的，下次启动时外壳在单实例确立后、原生服务启动前，经更新助手 `staged` 离线找出已下载、验签有效且版本高于本机的最高构建，再以 `launch` 直接交接换装，由新版确认就绪（失败照旧回滚到原版本）；每个构建只在启动时自动尝试一次（助手在更新缓存写入 `tauri-<hash>.launch` 标记；页面发起的更新换装或新版确认失败回滚时同样写入），之后改由页面提示，同版本重建与经 `coda://` 链接打开的那次启动不自动换装。macOS 换装期间保持启动字标，Windows、Linux 暂无进度提示。用户也可在“设置 → 关于”查看更新提示（有新版本时仅提示「有新版本」，不锁定为「更新已就绪」），手动点击打开弹窗主动拉取远端最新版、下载并重启应用。关于页的交流群为 QQ 交流群，行内附带群号 `1131025199` 的加群超链接，“展示二维码”弹层使用 `apps/desktop/ui/src/assets/qqCommunity.png` 原图按比例完整显示。Windows 更新交换程序目录，保留 `data/` 和 `WebView2/`；卸载时也默认保留这些数据，选择“同时删除用户数据”才会一并清理。Linux 系统包使用原格式手动覆盖。历史 Linux 验证仅覆盖当时 DEB 的启动检查，RPM 安装与 Flatpak 沙箱运行仍待实测。DEB/RPM 数据保留在 `~/.local/share/coda-bot/data`，Flatpak 使用自己的 `XDG_DATA_HOME`。

内置节点与扩展按构建 hash 同步：升级或降级后首次启动会替换同名内置插件；Windows 同版本重装也会触发同步。普通重启不重复覆盖。技能按首次初始化规则处理，保留已有文件；第三方插件和用户素材不随内置节点、扩展的同步被覆盖。旧专用 `providers` 目录只按不可逆迁移清理，不再初始化。


## 项目结构

源码归属与依赖方向见[工程目录与平台共享](./platformLayoutDesign.md#2-目录与交付对象)。按功能排查见[项目全景](./projectMap.md)，按包定位运行 `bun run map --packages`。工作区命令在 [scripts/workspace](../scripts/workspace/readme.md)，平台构建脚本随[桌面外壳](../apps/desktop/shell/readme.md)维护。
