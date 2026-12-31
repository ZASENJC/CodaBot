# 文档地图

## 第 1 步：所有任务先读

1. 先读[总纲](../AGENTS.md)及其指定的私有运维规则，按任务选下表与总纲细则，跨域去重。
2. 用 `git status` 和 `git log -10 --format="%h %s%n%b"` 核对分支、改动、验证与限制，避开他人工作。

## 第 2 步：按任务类型补读

功能定位用 `bun run map 关键词` 或 `rg -n -F 关键词 docs/featureMap.md` 查[功能地图](./featureMap.md)，跨层看[全景](./projectMap.md)。长文按节读，如 `bun run map --section docs/developerWhitepaper.md 2.4`。

改动前读所涉主目录（[apps](../apps/readme.md)、[services](../services/readme.md)、[modules](../modules/readme.md)、[crates](../crates/readme.md)、[packages](../packages/readme.md)、[plugins](../plugins/readme.md)、[scripts](../scripts/readme.md)）、模块的 `readme.md` 及下表相关章节。

### 权威规范

| 任务 | 必读入口 |
| --- | --- |
| 客户端 Rust、路由、锁、钥匙串、插件 | [开发白皮书第 2–3 章](./developerWhitepaper.md#2-客户端-rust-宿主模块开发规范)及对应 crate |
| 跨语言契约 C1–C4 | 白皮书第 3 章、[TS 契约](../packages/contracts/readme.md)、[Rust 契约](../crates/codaContracts/readme.md) |
| 产品归属、模块、独立 App、内核 | [产品系列第 1–6 节](./productFamily.md#1-产品系列)、[产品模块](../modules/readme.md)、[模块边界](./moduleBoundaries.md) |
| 界面、分屏与多窗口 | [桌面界面](../apps/desktop/ui/readme.md)、[设计系统](./designSystem.md)、[分屏](./moduleSplitDesign.md) |
| 多语言 | 仅用户明确要求时做，读[词条规范](../packages/i18n/readme.md) |

### 业务入口与立项

本表只登记入口。进度和待验收项看各文档开头的状态行，产品阶段见[产品状态表](./productFamily.md#7-后续工作路线)。实际行为以源码为准。

| 领域 | 按需补读 |
| --- | --- |
| 生活助手、记账、备忘、提醒与个人记录 | [生活助手](./lifeAssistantDesign.md) · [智能记账与生活记忆](./lifeAssistantDesign.md#智能记账与生活记忆) · [主钱包与子钱包](./lifeAssistantDesign.md#主钱包与子钱包) · [新建子钱包与历史账单](./lifeAssistantDesign.md#新建子钱包与历史账单) · [iCloud 同步](./lifeAssistantDesign.md#icloud-同步) · [数据生命周期与本机清理](./lifeAssistantDesign.md#数据生命周期与本机清理) |
| 工程目录、平台划分与共享包 | [工程目录与平台共享](./platformLayoutDesign.md)、[通用控件](../packages/ui/readme.md)、[对话展示](../packages/botUi/readme.md)、[设备支持](./rules/products.md#设备支持) |
| 原生工具、MCP | 白皮书 §3.2、4–6 章、[Runtime](../crates/codaRuntime/readme.md)、[原生工具与构建](./nativeToolsAndRustBuildDesign.md)、[宿主](../crates/codaHost/readme.md)与[接口](../packages/host/readme.md) |
| 插件 | 白皮书第 4–6 章、对应脚手架或规范（[工具](../plugins/toolScaffold/readme.md)、[节点](../plugins/nodeScaffold/readme.md)、[扩展](../plugins/extScaffold/readme.md)、[团队](../plugins/teamScaffold/readme.md)、[技能](../plugins/skills/readme.md)） |
| 对话、权限 | [权限管理中心](./permissionCenterDesign.md)、[Bot](./botMode.md)、[审查链路](./corePluginBotArchitecture.md)、[上下文](./memoryAndContext.md)、[分层记忆](./tieredMemoryDesign.md) |
| 移动端（原生 iOS / iPadOS）、跨端接口与可信接力 | [iOS 原生客户端](./iosNativeDesign.md)、[Harness 接力直达](./harnessRelayDirectDesign.md)、[手机本机工具](./iosLocalToolsDesign.md)、[位置与周边](./iosLocationDesign.md)、[原生界面](./designSystem.md#133-原生-ios-与-ipados)、[跨端交接](./crossDeviceHandoff.md)、[原生应用](../apps/ios/readme.md)、[共享契约](../packages/contracts/readme.md)、[白皮书 §3.4](./developerWhitepaper.md) |
| Bot 主工作机、历史同步与单聊接力 | [对话同步](./botContinuity.md)、[会话一览](./botRelaySessionsDesign.md)、[设备规则](./rules/bot.md#主工作机与对话同步)、[iOS](./iosNativeDesign.md) |
| Bot 单聊本地内核与模块调用 | [单聊内核与验收](./botLocalKernelsDesign.md)、[Bot 规则](./rules/bot.md#单聊本地内核)、[外部内核](./rules/harness.md) |
| Bot 专项 | Bot、Runtime 及 [Bot 包](../packages/bot/readme.md)、[群聊](./botGroupChatDesign.md)、[分叉](./subagentForkDesign.md)、[目标](./sessionGoalDesign.md)、[IM 与 QQ](./imConnectorDesign.md) |
| 浏览器 | [受控浏览器](./browserUseDesign.md)、Harness 远程 §8.2、§9 和 Runtime |
| Work | [后端](../crates/codaWork/readme.md)、[协作空间](./workWorkspaceDesign.md)、[工具包](./workWorkspaceToolkitDesign.md)、[MCP 指南](./workspaceMcpGuide.md) |
| 原生文档 | [codaDocs](../crates/codaDocs/readme.md)、[引擎](./codaDocsDesign.md)、[会话](./codaDocsCoreDesign.md)、[Word](./codaDocsWordDesign.md)、[Excel](./codaDocsExcelDesign.md)、[PDF](./codaDocsPdfDesign.md)、[PPT](./codaDocsPptDesign.md) |
| Science | [科研设计](./scienceDesign.md)、[改用外部内核](./externalKernelDesign.md)、[前端](../modules/science/readme.md)、[后端](../crates/codaScience/readme.md) |
| News | [资讯设计](./newsDesign.md)、[官方推送](./newsOfficialFeedDesign.md)、[前端](../modules/news/readme.md)、[后端](../crates/codaNews/readme.md)、[云端](../services/news/readme.md) |
| Harness | [前端](../modules/harness/readme.md)、[后端](../crates/codaHarness/readme.md)、[本机内核](../crates/codaLocalKernel/readme.md)、[会话指令](./harnessSlashCommandsDesign.md)、[ACP 与 Grok Build](./harnessAcpDesign.md)、[dsh](./harnessDshDesign.md)、[本机内核管理与通用 ACP 登记](./harnessKernelManagerDesign.md)、[改用外部内核](./externalKernelDesign.md)、[会话工具包](./harnessSessionToolkitDesign.md)、[Codex 会话、目标与计划模式](./harnessCodexDesign.md) |
| Harness 远程 | [VPS](./harnessRemoteDesign.md)、[工具包](./harnessRemoteToolkitDesign.md)、[远端助手](../crates/codaHarness/agent/readme.md)、[联调](./harnessRemoteLinkDesign.md)、[终端会话](./harnessTermViewDesign.md)（含远程 Codex，涉及内核补读 ACP） |
| Web 媒体画布 | [共享画布](../packages/canvas/readme.md)、[设计与验收](./webCanvasDesign.md)、[独立应用](../apps/web/readme.md) |
| 浏览器接力、账号与登录 | [模块边界](./moduleBoundaries.md)、[跨端交接](./crossDeviceHandoff.md)、[浏览器接力](./cloudRuntime.md)、[登录与票据服务](../services/relayBrowser/readme.md)、[中继 Worker](../services/relay/readme.md)、[OIDC](../packages/identity/readme.md) |
| 远控 | 跨端交接、[远控进程](../crates/codaRemoteDesktop/readme.md)、[自建中转](../deploy/selfHostedTurn/readme.md)、[桌面控制](./remoteDesktopDesign.md)、[媒体与多屏](./remoteDesktopMediaDesign.md)、[设备屏幕](./deviceScreenDesign.md)（UU 远程适配） |
| 生成、自定义供应商、Magpie | [媒体兼容](./mediaCompatibilityLayer.md)（自定义见第 1、4 节）、[供应商](../packages/providers/readme.md)、[音乐](../packages/music/readme.md) |
| B 站音源解析、提取与上传 | [B 站音源](./mediaCompatibilityLayer.md#b-站音源)、[原生媒体插件](../crates/codaRuntime/src/builtinTools/mediaGeneration.rs)、[音乐来源收据](../crates/codaRuntime/src/routes/music/upload.rs) |
| 稳定性 | [Core](../crates/codaCore/readme.md)、[问题反馈](../services/feedback/readme.md)、[匿名统计](../services/telemetry/readme.md)、[诊断日志](./diagnosticLogDesign.md)、[Windows 退出](./windowsQuitLingeringDesign.md)与[桌面壳](../apps/desktop/shell/readme.md)、[连续性与用量](./productReliabilityPlan.md) |
| 宿主依赖与性能 | [宿主解耦](./codaDecouplingPlan.md)与[累计性能](./codaDecouplingPlan.md#累计性能实测)，Runtime 模块互引用 `bun run map --deps` 查 |
| 构建、安装、发布 | [贡献指南](../CONTRIBUTING.md)、[开发指南](./development.md)、[工作区命令](../scripts/workspace/readme.md)、[本地更新服务](../scripts/updateServer/readme.md)、[Windows 快捷方式](./windowsStartMenuShortcutDesign.md)、Harness Linux [验收](./harnessLinuxTestSpec.md)与[空表](./harnessLinuxTestRecord.md)（实测记录留仓外） |

## 第 3 步：文档里查不到时

依次查目录说明、契约和脚手架、同类实现与宿主登记、`git log -- 路径`。先在命中模块用 `rg -n -F selectDisplay` 查符号，再扩大范围。找全调用方并按例登记。仍影响行为或数据且不确定时先问用户。

## 第 4 步：交付前

按总纲与白皮书 §6.3 验证、同步文档，说明未验项。删本次临时脚本、插件包和数据，仅按 PID 停止自己启动的进程。
