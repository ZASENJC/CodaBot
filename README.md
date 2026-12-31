<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/heroDark.webp" />
    <img alt="Coda Bot：和它说，或者自己来。装在你自己设备上的开源个人 Agent" src="./docs/assets/readme/heroLight.webp" width="100%" />
  </picture>
</p>

<p align="center">
  <a href="https://codabot.app/#download"><strong>下载</strong></a> ·
  <a href="https://qcn7xdsqgc4z.feishu.cn/docx/RXFqdgR2Xo0dXZxGfd0cZCGgnwf">使用教程</a> ·
  <a href="#写插件">写插件</a> ·
  <a href="#参与开发">参与开发</a> ·
  <a href="./docs/readme.md">文档目录</a> ·
  <a href="./LICENSE">MIT 许可</a>
</p>

**Coda Bot** 是装在你自己设备上的个人 Agent。你说要做什么，它去搜资料、整理文件、操作网页、按时提醒你。删除文件、推送代码这类有后果的操作，它会先停下来问你。想亲手做的时候，还有画布、编程、科研和资讯四个模块。

软件开源免费，对话和文件留在你的设备上。模型可以登录账号使用，也可以接自己的 API Key，或者连本机的 Ollama，不登录也能用。

> 目前是内测版，更新很勤。主要在 Mac 上开发和验证，其他平台还没有完整验收。

## 能帮你做什么

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./apps/site/src/images/iosDark.webp" />
    <img alt="iPhone 上的 Coda 开场、推荐任务和底栏" src="./apps/site/src/images/iosLight.webp" width="260" />
  </picture>
  <br />
  <sub>原生 iOS 客户端</sub>
</p>

- **查资料、写文档**：搜网页、读来源，整理成 Word、Excel、PDF 或 PPT，放进工作区。
- **操作网页**：用一个不带你登录状态的临时浏览器。要输密码、付款或填验证码时，交还给你。
- **到点提醒、定期检查**：每天一次，或每隔几分钟到几天看一眼。应用要开着，错过的下次启动补上。
- **做长任务**：设一个目标，它会一轮接一轮做下去，一段最多跑几轮由你定。
- **几个 Coda 一起聊**：每个可以有自己的人设、模型和工作文件夹，也能把 2–12 个拉进一个群。
- **记得你的习惯**：记忆可以查看、修改和删除，也能导入 Claude Code、Codex 里已有的记忆。
- **接进 QQ**：扫码接入 QQ 官方机器人，在群聊和单聊里用。
- **手机接着聊**：手机连上电脑后，可以继续电脑上的对话，任务仍在电脑上执行。

在电脑上单聊时，还可以把内核换成本机的 [Codex 或 Antigravity](./docs/botLocalKernelsDesign.md)。各项功能的规则和限制见 [Bot 说明](./docs/botMode.md)。

## 四个模块

<table>
  <tr>
    <td width="50%" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/workDark.webp" />
        <img alt="Work 画布：脚本、两张图片和配乐连到一段视频" src="./docs/assets/readme/workLight.webp" />
      </picture>
      <p><strong>Work · 画布与协作</strong></p>
      <p>把文字、图片、视频、配音和音乐连成一条流程，依次生成。「文件」里可以编辑 Word、Excel、PDF 和 PPT。协作空间有待办、文档、知识库和调研表，数据放本机或你自己的 Cloudflare。</p>
    </td>
    <td width="50%" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/harnessDark.webp" />
        <img alt="Harness 工作台：左边是多个内核的会话，中间是步骤与代码改动，右边是远程主机终端" src="./docs/assets/readme/harnessLight.webp" />
      </picture>
      <p><strong>Harness · 编程工作台</strong></p>
      <p>内核由你选：本机用 Codex、Antigravity、DeepSeek Harness 或 [Grok Build](./docs/harnessAcpDesign.md#grok-build)，远程主机上还能用 Claude Code。会话、代码改动和 Git 都在一个窗口里。会话之间可以互相发消息，也能让一个会话把活分给不同的内核和模型去写、去审。用 SSH 连上服务器，右侧就是真终端，也能同步代码和转发端口。</p>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/scienceDark.webp" />
        <img alt="Science 工作区：左边是文献和知识卡，中间是研讨，右边是带引用的文稿" src="./docs/assets/readme/scienceLight.webp" />
      </picture>
      <p><strong>Science · 论文工作区</strong></p>
      <p>搜 arXiv、bioRxiv、medRxiv、PubMed 和 OpenAlex，只读接入本机 Zotero。AI 只提修改建议，由你逐条接受。几个模型可以开圆桌互相挑错，Python 和 R 画的图每一版都能回退。</p>
    </td>
    <td width="50%" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/newsDark.webp" />
        <img alt="News 早报：头条、模型与工具等栏目，顶部显示正在运行的编程任务" src="./docs/assets/readme/newsLight.webp" />
      </picture>
      <p><strong>News · 科技资讯</strong></p>
      <p>每天早晚两期，外加实时快讯和你自己的 RSS 订阅。英文文章可以双语对照，也能让 AI 锐评几句。等代码跑完的时候，按 <kbd>Cmd/Ctrl</kbd>+<kbd>Shift</kbd>+<kbd>N</kbd> 从侧边拉出来看。</p>
    </td>
  </tr>
</table>

Work、Harness 和 Science 在「设置 → 模块」里按需下载，可以关闭或删除；News 随应用提供，可以关闭。删除模块不会删掉你的工程和会话。

上面是真实界面，工程、主机、批注和资讯都是示例，画布里的图片由 AI 生成。

生成图片、视频和配音，目前要先接入自己的模型服务。远程主机、Office 文档编辑和 Cloudflare 部署等功能还没有在各平台完整验收，进度写在[对应的设计文档](./docs/docMap.md)开头。

## 交给它，也放心

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/trustDark.webp" />
    <img alt="默认档下，Coda 直接做日常操作；删除文件、推送代码、对外发送数据前先问你；格式化磁盘、删除用户目录这类操作永远不做" src="./docs/assets/readme/trustLight.webp" width="100%" />
  </picture>
</p>

- **三档权限**。在「设置 → 权限管理」选择智能授权、手动确认或完全访问，按角色覆盖默认值，查看近期授权。外部内核的原生权限由内核管理，对话里的 Coda 工具可单独选择智能允许或完全访问。
- **定时任务**：运行时你不在场。需要授权、任务里又没写明的操作不会执行，先记下来，等你批准后再补跑。
- **外部内核**：Codex、Antigravity、DeepSeek Harness 和 Grok Build 自带的工具不走上面的审查，按它们自己的权限设置执行。它们要授权时，卡片会显示在 Coda 里。
- **数据**：对话和文件默认在 `~/.coda`（Windows 在安装目录的 `data\coda`），是没有加密的普通文件。账号令牌和模型 API Key 放在系统钥匙串，取不到钥匙串时会直接报错，不会改存成明文。
- **匿名统计**：默认开启，记录使用时长、版本、系统和功能使用次数，不含对话、文件和账号。可以在「设置 → 通用 → 隐私」关闭。

完整规则见 [Bot 说明](./docs/botMode.md)和[架构白皮书](./docs/developerWhitepaper.md)，安全漏洞请按[安全策略](./SECURITY.md)私下报告。

## 下载安装

从 **[codabot.app](https://codabot.app/#download)** 或 [GitHub Releases](https://github.com/ZASENJC/codabot/releases) 下载。

| 平台 | 要求 | 安装包 | 说明 |
| --- | --- | --- | --- |
| **macOS** | Apple 芯片，macOS 13 及以上 | `.dmg` | 主要开发和验证的平台，不支持 Intel |
| **Windows** | 64 位（x64） | `.exe` | 不需要管理员权限 |
| **Linux** | 64 位（x64） | DEB、RPM、Flatpak | 更新时要重新下载安装包 |
| **iPhone / iPad** | iOS、iPadOS 26 及以上 | 暂无 | 没有公开安装渠道，要用自己的 Apple 签名[从源码构建](./apps/ios/readme.md) |

macOS 和 Windows 版会在后台下载更新，重启应用即可完成安装。桌面版第一次启动会打开开机自启，不需要可以在「设置 → 通用」里关掉。网页版入口暂未开放。

<details>
<summary>第一次打开被系统拦下，或从旧版升级</summary>

- **macOS**：把 Coda Bot 拖进「应用程序」后，如果提示已损坏或无法验证，在终端执行 `xattr -dr com.apple.quarantine "/Applications/Coda Bot.app"`。安装包还没有做苹果公证。
- **Windows**：出现 SmartScreen 提示时，点「更多信息」→「仍要运行」。
- **Linux**：`sudo apt install ./coda-*-linux-x64.deb`，或 `sudo dnf install ./coda-*-linux-x64.rpm`，或 `flatpak install --user --reinstall ./coda-*-linux-x64.flatpak`。
- **从早期的 Electrobun 版升级**：不能自动更新。先卸载旧版并保留用户数据，再安装新版。

</details>

用法问题可以看[使用教程](https://qcn7xdsqgc4z.feishu.cn/docx/RXFqdgR2Xo0dXZxGfd0cZCGgnwf)，或到 QQ 群 `1131025199` 里问。缺陷和建议请提 [Issue](https://github.com/ZASENJC/codabot/issues)。

## 写插件

先看要加的东西跑在哪里，再决定用哪一种：

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/pluginDark.webp" />
    <img alt="工具插件在隔离沙箱里运行；画布节点和文件扩展直接在应用页面里运行；技能和 Agent 团队是说明文字；MCP 连接外部进程" src="./docs/assets/readme/pluginLight.webp" width="100%" />
  </picture>
</p>

| 想做什么 | 用哪种 | 从哪开始 |
| --- | --- | --- |
| 给 Coda 加一个新本事，比如查你公司的接口 | **工具插件** | [工具脚手架](./plugins/toolScaffold/readme.md)，或直接在对话里让 Coda 帮你写 |
| 给 Work 画布加一种节点 | **画布节点** | [节点脚手架](./plugins/nodeScaffold/readme.md) · [内置节点](./plugins/nodes/readme.md) |
| 让 Work 打开一种新的文件格式 | **文件扩展** | `bun run create:ext 名称` · [扩展脚手架](./plugins/extScaffold/readme.md) |
| 教 Coda 按固定步骤做一件事 | **技能** | 写一份 `SKILL.md`，参考[内置技能](./plugins/skills/readme.md) |
| 定几个角色，分工合作 | **Agent 团队**（测试中，设置里还不能导入） | [团队脚手架](./plugins/teamScaffold/readme.md) · [内置团队](./plugins/teams/readme.md) |
| 接入现成的 MCP 服务，或让 Claude Code、Cursor 调用 Coda | **MCP** | 「设置 → 插件与 MCP」，[说明](./docs/development.md#-插件与模型扩展) |

自己写的工具插件能用在 Coda 对话、Work 和对外 MCP 里，Harness 与 Science 的会话暂时用不到。

### 写一个工具插件

下面这个插件统计一段文字的字数和行数。脚手架没有发布到 npm，所以先[克隆本仓库](#在本地跑起来)，再建 `plugins/textStats/`，放进这四个文件：

```ts
// src/v2.ts
import type { ToolPluginV2 } from "@coda/tools-scaffold/runtime";

const plugin: ToolPluginV2 = {
  createTools() {
    return [{
      name: "textStats",
      description: "统计一段文字的字符数和行数。",
      parameters: {
        type: "object",
        properties: { text: { type: "string", minLength: 1, maxLength: 20000 } },
        required: ["text"],
        additionalProperties: false,
      },
      async execute(args, signal) {
        signal.throwIfAborted();
        const text = String(args.text);
        const chars = [...text].length;
        const lines = text.split("\n").length;
        return {
          content: [{ type: "text", text: `共 ${chars} 个字符，${lines} 行` }],
          details: { chars, lines },
        };
      },
    }];
  },
};

export default plugin;
```

<details>
<summary><code>buildV2.ts</code>、<code>package.json</code> 和 <code>tsconfig.json</code></summary>

```ts
// buildV2.ts
import { createToolConfig } from "@coda/tools-scaffold";

await createToolConfig({
  name: "textStats",
  displayName: "文字统计",
  description: "统计一段文字的字符数和行数。",
  entry: "src/v2.ts",
  capabilities: {},
}, import.meta.url);
```

```json
{
  "name": "@coda/tool-text-stats",
  "version": "0.0.1",
  "license": "MIT",
  "private": true,
  "type": "module",
  "scripts": { "build": "bun buildV2.ts", "typecheck": "tsc" },
  "dependencies": { "@coda/host": "workspace:*" },
  "devDependencies": { "@coda/tools-scaffold": "workspace:*" }
}
```

```json
{ "extends": "../../tsconfig.base.json", "include": ["buildV2.ts", "src"] }
```

</details>

```sh
bun install
bun run --cwd plugins/textStats typecheck
bun run --cwd plugins/textStats build      # 生成 build/toolsV2/textStats.tool.js
```

然后在「设置 → 插件与 MCP → 插件市场 → 安装插件」里选这个文件，就能在对话里用了。

### 安装和安全

- **需要额外能力的工具插件**：访问网络、读写文件、存数据这些能力，要写在 `capabilities` 里。这类插件不能从设置导入，要让 Coda 在对话里安装，由你在授权卡上点头。密钥请用 `secretStore` 存进系统钥匙串，普通配置项在本机是明文。
- **画布节点、文件扩展和工具插件附带的界面卡片**：直接在应用页面里运行，和应用同权限。安装别人的包之前，先确认来源。
- **版本号**：更新时必须比已装的版本高，按 SemVer 2.0.0 比较。
- **网页安装**：网页可以用 `coda://install` 链接请求安装，应用会先让你确认类型和下载地址。
- **对外 MCP**：默认关闭。开启后，拿到令牌的客户端按「完全访问」执行，不会逐次弹授权卡，令牌只给信得过的程序。

全部规范见[架构白皮书](./docs/developerWhitepaper.md)和[开发与扩展指南](./docs/development.md)。

## 参与开发

### 架构

桌面和 iOS 各自在本机运行一个 Rust 宿主。iPhone 和 iPad 可以独立聊天，也可以通过接力操作电脑上的会话和模块。工程文件留在电脑上。

浏览器先打开[接力选机页](./services/relayBrowser/readme.md)，选定电脑后再加载这台电脑提供的桌面界面。[独立 Web 画布](./apps/web/readme.md) 可单独构建为 Docker 镜像，用浏览器编辑画布并通过账号网关生成图片、音乐和视频。[Android](./apps/android/readme.md) 目前只预留目录。

```mermaid
flowchart TB
  subgraph phone["iPhone 与 iPad"]
    ui["Swift / UIKit · apps/ios"] --> lib["coda-ios 静态库"]
    lib --> local["codaRuntime · 手机宿主"]
  end
  subgraph desktop["Windows、macOS 与 Linux"]
    vue["Vue · apps/desktop/ui"] --> shell["Tauri 2 · apps/desktop/shell"]
    shell --> host["codaRuntime · 桌面宿主"]
    vue --> pages["modules · Work / Harness / Science / News 界面"]
    host --> modules["crates · 各产品原生业务"]
    host --> external["codaLocalKernel · 外部内核"]
  end
  local -->|本机对话| kernel["codaKernel · 内置 codacli"]
  host -->|内置回合| kernel
  portal["浏览器登录与选机 · services/relayBrowser"] -->|选择电脑| bridge["中继 · services/relay"]
  bridge -->|转发到所选电脑| host
  local -->|电脑会话与模块| relay["设备接力"]
  relay --> host
  modules -->|Harness 远程终端| remote["SSH 远程主机"]
  kernel --> models["模型网关或自定义供应商"]
```

两端复用 `codaCore` 管理数据目录、钥匙串和文件锁。代码归属见[目录与平台共享](./docs/platformLayoutDesign.md#2-目录与交付对象)，请求路径见[项目地图](./docs/projectMap.md#全景)，依赖方向和插件边界见[开发白皮书](./docs/developerWhitepaper.md)。

内置内核、外部内核自带工具和宿主注入的工具包各有授权流程。

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="./docs/assets/readme/turnDark.webp" />
    <img alt="内置内核的每次工具调用都经 reviewToolCall 审查；外部内核用 Coda 注入的工具包时，Science 同样审查，Harness 里有后果的操作弹授权卡；内核自带的工具按它自己的权限执行" src="./docs/assets/readme/turnLight.webp" width="100%" />
  </picture>
</p>

### 在本地跑起来

先装好 Git、[Rust 稳定版](https://rustup.rs)（1.98 或更新）和 Bun 1.4.4。Windows 还需要 MSVC 与 WebView2，macOS 需要 Xcode，Linux 需要 GTK 与 WebKitGTK 4.1，细节见[贡献指南](./CONTRIBUTING.md#桌面开发)。

```sh
git clone https://github.com/ZASENJC/codabot.git
cd codabot
bun install --frozen-lockfile
bun run dev:plugins   # 第一次运行，或改过画布节点、文件扩展、团队之后
bun run dev           # 打开桌面窗口，改前端会即时刷新
```

开发数据放在 `.tauriDev/`，和你平时用的 Coda 分开。没有账号也能开发：在「设置 → 模型供应商」里填一个 OpenAI 或 Anthropic 兼容的接口就行。Harness 和 Science 的单聊还要在电脑上装一个外部内核。

| 命令 | 用途 |
| --- | --- |
| `bun run map 文档保存` | 按功能、接口或文件名找源码 |
| `bun run typecheck` | 检查前端和各个包的 TypeScript、Vue |
| `cargo check --workspace --locked` | 检查全部 Rust 模块。macOS、Windows 上加 `--exclude coda-harness-agent` |
| `cargo clippy --workspace --locked` | Rust 静态检查，其他平台同上 |

桌面打包使用 `bun run build`。先按[桌面构建准备](./docs/development.md#桌面构建准备)配置原生依赖和服务地址。

### 代码在哪里

| 要改什么 | 去哪里 |
| --- | --- |
| 桌面界面 | [`apps/desktop/ui`](./apps/desktop/ui/readme.md) |
| 浏览器登录与选机 | [`services/relayBrowser`](./services/relayBrowser/readme.md) |
| 通用控件与对话展示 | [`packages/ui`](./packages/ui/readme.md) · [`packages/botUi`](./packages/botUi/readme.md) |
| 四个模块的界面 | [`workbench`](./modules/workbench/readme.md)（Work）· [`harness`](./modules/harness/readme.md) · [`science`](./modules/science/readme.md) · [`news`](./modules/news/readme.md) |
| iPhone 与 iPad | [`apps/ios`](./apps/ios/readme.md) |
| 工作区命令与本地更新服务 | [`scripts`](./scripts/readme.md) |
| 窗口、安装和更新 | [`apps/desktop/shell`](./apps/desktop/shell/readme.md) |
| 对话、工具、记忆和 MCP | [`codaRuntime`](./crates/codaRuntime/readme.md)，内置工具在 `src/builtinTools/` |
| 节点、文件扩展、团队、技能与脚手架 | [`plugins`](./plugins/readme.md) |
| 权限审查和提示词 | [`packages/bot`](./packages/bot/readme.md) |
| 其他 Rust 模块和依赖关系 | [`crates`](./crates/readme.md) |
| 前后端接口类型、设计变量 | [`packages/contracts`](./packages/contracts/readme.md) · [`packages/tokens`](./packages/tokens/readme.md) |
| 接力、协作空间、资讯、反馈和统计服务 | [`services`](./services/readme.md) |
| 官网与自建中转 | [`apps/site`](./apps/site/readme.md) · [`deploy`](./deploy/readme.md) |

### 提交之前

1. 先读[开发规范](./AGENTS.md)，再按[文档地图](./docs/docMap.md)找到这次改动要读的文档。
2. 从 `dev` 拉分支，PR 也开向 `dev`。一次只解决一个问题，受影响的文档一起改。
3. 客户端的后端和内置工具用 Rust 写。自有变量、函数、文件和目录用小驼峰。界面不用 Emoji，图标用 Tabler。
4. 仓库不收新的自动化测试，开向 `dev` 的 PR 也没有自动检查。请写清跑过哪些检查、手动验证了什么、还有什么没验。
5. 不要提交密钥、令牌、本机路径、主机地址或真实用户数据。

更完整的流程见[贡献指南](./CONTRIBUTING.md)，参与讨论前请看[行为准则](./CODE_OF_CONDUCT.md)。

| 想了解 | 看这里 |
| --- | --- |
| Rust 模块边界、跨语言接口、插件规范 | [架构白皮书](./docs/developerWhitepaper.md) |
| 某个功能的源码入口 | [功能地图](./docs/featureMap.md) · [项目地图](./docs/projectMap.md) |
| 产品归属、模块和独立应用 | [产品系列](./docs/productFamily.md) |
| 颜色、字号、动效和图标 | [设计规范](./docs/designSystem.md) · [移动端](./docs/mobileDesignSystem.md) |
| 打包、签名和发布 | [开发与扩展指南](./docs/development.md) |

## 许可证

[MIT](./LICENSE)。第三方依赖、字体与素材遵循各自的许可。
