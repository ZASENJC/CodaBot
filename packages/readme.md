# 共享包主目录（`packages`）

多端客户端调用入口与数据结构从 [contracts](./contracts/readme.md) 导出，像素等待状态来自 [tokens](./tokens/readme.md)。Vue 与 [原生 iOS](../apps/ios/readme.md) 分别呈现同一执行宿主的能力。

本目录存放前后端共享契约、领域与基础设施库、Bot 纯策略核心和共享界面。插件与脚手架见[插件目录](../plugins/readme.md)。Work、Harness、Science 和 News 的前端包见[产品模块](../modules/readme.md)。全仓硬性约束见 [`AGENTS.md`](../AGENTS.md)，插件与跨语言契约规范唯一以 [`docs/developerWhitepaper.md`](../docs/developerWhitepaper.md) 为准。

## 包分类索引

| 分区 | 子目录与说明文档 |
| --- | --- |
| **契约与基础层** | [`contracts`](./contracts/readme.md)（前后端共享类型与 C1–C4 契约源）、[`file`](./file/readme.md)（TS 唯一文件读写原语）、[`serverKit`](./serverKit/readme.md)（Bun 后端路由生成、校验与响应）、[`identity`](./identity/readme.md)（通用会话、浏览器客户端与 OIDC 工具） |
| **Bot、内核契约与宿主接口** | [`bot`](./bot/readme.md)（宿主无关人设、`workPrompt`、`operationSpecs` 与 `reviewToolCall` 权限策略，构建期内嵌进 Rust）、[`host`](./host/readme.md)（C1 v2 插件唯一宿主调用声明 `@coda/host`）、[`agentKernel`](./agentKernel/readme.md)（C3 v2 内核类型声明） |
| **跨节点共享** | [`nodeShared`](./nodeShared/readme.md)（节点与宿主复用的组件和组合式工具） |
| **媒体、音频与模型兼容** | [`media`](./media/readme.md)（生成编排与轮询）、[`providers`](./providers/readme.md)（模型协议与视频/音频兼容层）、[`music`](./music/readme.md) · [`musicServer`](./musicServer/readme.md)、[`ffmpeg`](./ffmpeg/readme.md)、[`asr`](./asr/readme.md) |
| **共享界面** | [`canvas`](./canvas/readme.md)（画布交互与布局）、[`ui`](./ui/readme.md)（通用控件与浮层）、[`botUi`](./botUi/readme.md)（对话正文、引用、附件和进度展示） |
| **界面资源、编辑器与多语言** | [`tokens`](./tokens/readme.md)（v3.0「辉光」设计语义 Token 单一真值包 `@coda/tokens`）、[`docEditors`](./docEditors/readme.md)（通用原生文档引擎共享前端包 `@coda/doc-editors`，随桌面交付，接力选机页不打包）、[`i18n`](./i18n/readme.md)（多语言字典与抽取）、[`modelIcons`](./modelIcons/readme.md)（模型厂商图标组件） |

## 模块边界摘要

- **只走公开导出**：跨包一律按 `package.json` 的 `exports` 导入包名，严禁穿透引用 `../<pkg>/src/*`，严禁从 `packages/*` 反向导入 `apps/*` 或 `services/*`。
- **唯一文件原语**：TS 侧读写磁盘统一经 `@coda/file`（及 `@coda/file/bun`），其他子包不得直接调用 `node:fs`、`Bun.file` 或 `Bun.write`。
