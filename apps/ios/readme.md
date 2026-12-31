# Coda Bot · iOS 与 iPadOS

接管 Harness 主会话后可在[内核菜单](./app/harness.swift)选择该会话的 Coda 工具授权。Bot 接力仅处理单次授权。研讨权限、默认规则与授权记录在电脑管理。

Harness 可信接力使用电脑上的 `claude` 内核，可选原生或 Coda 模型，远程 `claudeCode` 仍经 TUI。新建 Claude 与 Grok 会话先取得内核列表，再按可用来源预建草稿。Claude 会话列表按当前能力省略重命名。见[本机 Claude Code](../../docs/harnessAcpDesign.md#本机-claude-code)。

可在当前设备处理的授权卡在说明下方显示「允许…」。点按钮或卡片打开授权选项，选定后才提交决定。

最低系统 26。原生应用由 `codaIos.xcodeproj` 中的 Swift / UIKit 入口和 `coda-ios` Rust 静态库组成，复用根 Cargo workspace。产品范围、设备授权和验收清单见[立项设计](../../docs/iosNativeDesign.md)，跨端接口生成见[开发白皮书](../../docs/developerWhitepaper.md)。

## 入口

[账单编辑](./app/lifeBillFields.swift)逐笔核对金额、方向和用途。[分类管理](./app/lifeCategories.swift)预览二级分类及历史回填。[生活偏好](./app/lifePreferences.swift)按领域管理自动学习、固定规则与遗忘范围。

「生活 → [钱包](./app/lifeWallet.swift)」按期间查看主账或多个子钱包的去重汇总。[子钱包编辑器](./app/lifeWalletEditor.swift)支持修改[包含与排除条件组](./app/lifeWalletRules.swift)、启停自动匹配和选择历史范围，由宿主预览后确认保存。单笔快捷录入和编辑原账可通过[同步到子钱包](./app/lifeWalletPicker.swift)核对命中原因、手动加入、排除或恢复跟随规则。钱包归属和设备同步分别管理。

[账本](./app/lifeReport.swift)按月呈现收支、分类、子钱包用量和账单，同一文件负责写入当天汇总。iCloud 自动同步更新本机记录后，[进程内桥](./src/lib.rs)按轮次通知前台刷新。[小组件及控件](./widget/lifeWidget.swift)使用 WidgetKit 和 SwiftUI，主界面在 UIKit 处理[打开动作](./lifeWidgetSupport/lifeAction.swift)。签名时主应用和两个扩展均需同一 App Group。

[备忘录面板](./app/memoIsland.swift)从灵动岛漫开，合并语音、文字和图片录入，[轮廓](./app/islandBody.swift)由弹簧算好轨迹后交给系统播放。[语音输入](./app/speechInput.swift)与对话页共用，[说一句记账](./app/billVoice.swift)限定离线听写。[扫描整理](./app/scanEditor.swift)从[相机](./app/scanCamera.swift)、[照片或文件](./app/scanSource.swift)取页，在本机裁边、增强并识别文字，保存为可搜索的 [PDF](./app/pagedPdf.swift)。行为见 [iOS 页面](../../docs/lifeAssistantDesign.md#ios-页面)。[生活编辑器](./app/lifeEditor.swift)按需使用[单次定位](./app/phoneQuery.swift)。入口和限制见[日常管理](../../docs/lifeAssistantDesign.md#第四阶段日常管理)。

「生活同步」只授权已绑定主工作机。双方开启后由[前台同步](./app/botContinuity.swift)展示同步状态。[稍后处理](../../docs/lifeAssistantDesign.md#第三阶段可信同步与稍后处理)可指定电脑上的提示位置。

[快捷指令](./app/lifeIntents.swift)可在本机直接记录。[分享扩展](./share/lifeShare.swift)写入[共享队列](./lifeQueue/pending.swift)，从[生活收纳](./app/lifeCollection.swift)确认。主应用与扩展签名均需配置 [App Group](./life.entitlements)，开发和正式标识见 Xcode 工程的 `LIFE_HOST_ID`。

将快捷指令的「截屏」结果传给「智能记账」可处理单张图片。[Vision](./app/lifeCollection.swift)在本机读取文字候选、置信度与位置，经生活通道交给 [Rust 识别](../../crates/codaRuntime/src/life/receipt.rs)。仅在选择保留原图时随请求附上截图。主动收纳继续使用附件确认流程。

「生活 → [智能记账](./app/receiptPage.swift)」管理自动记账、通知金额与原图保留，分页核对待确认交易。可用时由本人请求 Apple 端侧模型按商品用途建议支出分类。[记账通知](./app/receiptNotice.swift)按原记录打开编辑，撤销带原批次和修订。系统投递、交易判重及[版面校准](../../docs/lifeAssistantDesign.md#交付前校准与验收)待联验。

[底栏](./app/moduleDock.swift)默认并列显示 Coda 和[生活](./app/life.swift)。轻点爱心小屋进入本机生活页，使用[记录编辑器](./app/lifeEditor.swift)和[系统日程与通知](./app/systemAgenda.swift)。系统日程副本通过当前应用标识对应的[回链入口](./app/lifeReport.swift)打开本机原记录。本机能力、工具与平台范围见[生活助手](../../docs/lifeAssistantDesign.md)。

[开场](./app/welcome.swift)将角色建议填入草稿。[Bot 对话](./app/bot.swift)在输入框左侧放附件，右侧共用一个内核与模型菜单。本机单聊选中模型后可按模型目录选择思考强度。主工作机单聊选中内核后，在同一菜单内直接切换到模型列表。打开内核菜单时预取账号模型，已授权的主工作机同时读取两种原生目录。点选后先展示缓存，后台刷新，电脑确认前暂不能选模型或发送。快速切换时顺序写回，等待中的选择只保留最后一项。Codex 只有一个入口，原生模型和 Coda 模型在模型菜单分组列出，选择对应模型时切换通道。本机群聊选择成员。主工作机单聊的原生选项和媒体能力来自[签名目录查询与宿主事件](../../docs/botLocalKernelsDesign.md#原生模型与对话)。

[对话页](./app/conversation.swift)支持快速置底和展开[工具调用参数与结果，含 JSON 格式化](../../docs/iosNativeDesign.md#消息正文与复制)，高德地图工具结果显示原生地图、路线叠加、地点标记、横向地点图片卡和天气预报卡。地点图片直接从高德返回的在线 URL 加载，使用进程内图片缓存和仅内存的 URL 缓存，不把图片写入会话目录。按消息标识提供[查找定位](./app/chatFind.swift)、左滑删除和长按菜单。工具、提问、附件和报错共用[消息卡片](./app/messageCard.swift)，正文图片由[在线图片](./app/onlineImage.swift)加载。[手机查询](./app/phoneQuery.swift)在回合中提供[当前位置、附近地点和天气](../../docs/iosLocationDesign.md)。[Markdown 解析](./app/messageMarkdown.swift)和[气泡排版](./app/markdownBody.swift)负责[消息正文与复制](../../docs/iosNativeDesign.md#消息正文与复制)。角色和群聊移除走[双向删除](../../docs/botContinuity.md#双向删除)。

[账号设置](./app/settings.swift)显示浏览器回调后的[登录进度](../../docs/botContinuity.md#登录处理)。仅退出登录和同账号换主工作机保留本机历史。切换账号并清理时，在[范围预览](./app/historyClear.swift)核对本机账号、设备、同步范围、未保存内容与数量，可先导出 CSV 账单。返回后重新预览，核对范围和不可撤销操作分别确认。

[手机宿主](../../crates/codaRuntime/src/mobile/clear.rs)处理本机记录、接力绑定、会话和附件。[共享队列](./lifeQueue/pending.swift)从最终复核到退出持有跨进程锁，主应用清除待收纳项和汇总，再核对[生活通知](./app/systemAgenda.swift)。设置页可查看中断进度并重新确认。清理范围见[本机清理设计](../../docs/lifeAssistantDesign.md#数据生命周期与本机清理)。

[主工作机](./app/botContinuity.swift)负责[按账号绑定](../../docs/botContinuity.md#切换账号与接力权限)、[离线与手动断开](../../docs/botContinuity.md#离线和手动断开)、前台同步、[缺失附件提示](../../docs/botContinuity.md#存量对话与附件)和切换前对齐，[执行端选择](./app/application.swift)按稳定角色标识接续。已绑定设备使用签名接口操作主工作机的三种单聊内核，Rust 维护授权与合并。见[对话同步](../../docs/botContinuity.md)。

| 位置 | 职责 |
| --- | --- |
| `app/application.swift`、`app/controls.swift` | Coda、生活与四个接力模块的导航、设备选择、iPad 分栏、系统菜单定位、编辑器和通用列表 |
| [触控反馈](./app/touchFeedback.swift) | 前台窗口的 UIKit 触感、菜单及确认操作 |
| [会话侧栏](./app/sessionSidebar.swift) · [会话卡片](./app/sessionCards.swift) | 模块一级页右划展开、卡片与底部操作、多选删除，复用 [Bot](./app/bot.swift) 列表和宽屏分栏 |
| `app/transport.swift`、`bridge.h`、`src/lib.rs` | Swift 桥接、[移动分块传输与取消](../../crates/codaRuntime/src/mobile/transport.rs)、宿主生命周期与[容器变更后的会话恢复](../../docs/iosNativeDesign.md#43-覆盖安装后的会话恢复) |
| `app/clientApi.swift`、`app/pixelFrames.json` | 跨端契约和设计资源的生成结果，不直接修改 |
| [首页卡片](./app/lifeCards.swift)、[表单行](./app/lifeForm.swift)、[记录列表](./app/lifeRecords.swift) | 生活各页共用的卡片、分组表单、缩略图和底部提示 |
| `app/moduleDock.swift`、`app/composerLight.swift`、`app/pixelStatus.swift` | 系统标签栏底栏、模块菜单和拖放编辑、输入与录音动效、像素状态 |
| `app/botPortraits.swift` | 按当前执行端和角色目录读取自定义头像，供列表、开场和群聊消息复用 |
| `app/modelMenu.swift`、`app/modelCatalog.swift`、`app/providerEditor.swift` | 圆形模型菜单、[模型的分组与命名](../../docs/designSystem.md#1114-模型选择d75)、[品牌图标](./app/modelIcon.swift)与[共用别名](../../packages/modelIcons/readme.md)、供应商配置与连接测试 |
| `app/bot.swift`、`app/conversation.swift`、`app/settings.swift` | 角色、房间、模型、交互卡与回复校验、记忆与账号 |
| `app/attachments.swift`、`app/attachmentStrip.swift`、`app/voiceClip.swift` | 系统照片与文件选择、草稿附件预览与移除、长按空输入区转写和电脑单聊的[原声录制](../../docs/iosNativeDesign.md#录制原声) |
| `app/work.swift`、`app/harness.swift`、`app/terminal.swift`、`app/science.swift`、`app/news.swift` | 电脑接力界面，程序与项目在电脑执行 |
| [Harness 本机会话](./app/harness.swift) | 可选择电脑上的 [Grok Build](../../docs/harnessAcpDesign.md#grok-build)，新建时选择原生或 Coda 模型，切换模型、思考强度和计划模式，接收授权与提问 |
| [外部内核提问页](./app/elicitForm.swift) | 表单提问的解析、校验与提交，规则同[桌面提问卡](../../modules/harness/src/acp/acpElicitForm.ts) |
| `app/harnessTui.swift`、`app/harnessInput.swift` | Harness 远程 TUI 会话页，与对话页共用的附件、命令、计划与任务输入栏。远程 Claude Code 和 Antigravity 工作中也可切换[已识别的权限模式](../../docs/harnessRelayDirectDesign.md#界面) |
| [本机内核操作](./app/harnessKernel.swift) | `dsh` 与 Codex 共用的操作、目标、计划、子代理与后台任务，显示哪些由电脑随会话给出。运行中从[对话页](./app/harness.swift)的标题或盾牌按钮切换[会话权限](../../docs/harnessRelayDirectDesign.md#界面) |
| `buildRust.sh`、`src/bin/iosRelease.rs` | Xcode 构建阶段、iOS 本地构建与签名导出 |

[应用图标](./app/appIcon.icon/icon.json)使用 Icon Composer，图层来自[品牌矢量标识](../../brand/logo/mark/logoMark.svg)。外观见[原生界面](../../docs/designSystem.md#133-原生-ios-与-ipados)。

## 开发

在 Apple 芯片 Mac 安装支持 iOS 26 的 Xcode 和模拟器运行时。在仓库根目录执行下列命令。

```sh
rustup target add aarch64-apple-ios aarch64-apple-ios-sim
xed apps/ios/codaIos.xcodeproj
```

选择 `codaIos` 和 iPhone 或 iPad 模拟器。Xcode 解析锁定的 SwiftTerm 后，如提示启用构建插件，请先核对来源、版本和生成器。Xcode 构建阶段会自动链接对应目标的 Cargo 产物。使用命令行时让 Xcode 根据目标选择 SDK，避免给在 Mac 上运行的包插件强制指定手机 SDK。

```sh
xcodebuild -project apps/ios/codaIos.xcodeproj -scheme codaIos -configuration Debug -destination 'generic/platform=iOS Simulator' build
```

模拟器调试保留 Xcode 默认的本地签名和应用标识，供系统钥匙串识别。关闭签名会导致凭据无法保存。构建参数中仅对未签名的通用真机产物禁用签名。

Release 显示为 Coda Bot，使用 `app.codabot.ios`。Debug 显示为 Coda Dev，使用 `app.codabot.ios.dev`。两者各有独立的数据容器和 App Group。商店版本和构建号在 [app.xcconfig](./app.xcconfig) 维护，团队配置与本地导出见[开发与构建](../../docs/development.md#原生-ios-构建)。

[iCloud 同步和设备直连](./app/readme.md)分别授权。生活 iCloud 默认关闭。主应用按需在本机 `xcuserdata/signing.xcconfig` 或 Xcode 构建设置中指定 `CODA_LIFE_CLOUDKIT = YES`、`CODA_LIFE_CLOUDKIT_CONTAINER` 和 `CODA_LIFE_CLOUDKIT_ENVIRONMENT`（默认 `Development`，可选 `Production`）。容器、环境需与 [macOS](../desktop/shell/readme.md#开发构建与更新) 及签名授权一致。此时主应用选择[含 CloudKit 的授权文件](./lifeCloud.entitlements)，分享和小组件扩展沿用 [App Group](./life.entitlements)。[原生桥](../../crates/codaRuntime/src/life/cloudKit.m)从 arm64 主程序的签名属性列表核对权限，无法核实时返回不可用。私有库结构和宿主接口见 [Runtime](../../crates/codaRuntime/readme.md)。

模拟器与真机分别验收。SwiftTerm 使用 MIT 许可证，来源与版本见 [SwiftTerm 1.99.6](https://github.com/migueldeicaza/SwiftTerm/tree/v1.99.6)。
