# Coda 宿主与 Harness 解耦

> 状态：2026-12-13 经 [PR #110](https://github.com/ZASENJC/codabot/pull/110) 合入 `dev`，代码全部落地，待实机验收，范围见[第 8 节](#8-待验收)。
>
> 本文只写后来改代码仍要遵守的边界、最终性能对照和待验收项。分批过程、提交对照、改造前的分析和逐批数字已删去，完整原文用 `git show 3e442628:docs/codaDecouplingPlan.md` 查看。
>
> 实现细节见 [Runtime](../crates/codaRuntime/readme.md)、[外部内核层](../crates/codaLocalKernel/readme.md)、[内核适配](../crates/codaKernel/readme.md)和 [Harness 前端](../packages/harness/readme.md)。

## 1. 目标边界

每类状态只有一个决定者。其他模块借用结果，不另存一份，也不替它下结论。

| 责任 | 唯一决定者 | 其他模块能做什么 |
| --- | --- | --- |
| 宿主生存期 | 桌面 [`Native`](../apps/desktop/shell/src/native.rs)、Android [`MobileHost`](../crates/codaRuntime/src/mobile/mod.rs) | 短期借用。异步回调发现宿主已释放就停止 |
| 请求身份、设备来源、工程租约 | 入口适配器、[分派器](../crates/codaRuntime/src/dispatch.rs)和 `Leases` | 使用已验证的 [`RequestContext`](../crates/codaRuntime/src/request.rs)，不能自己构造更高权限 |
| 哪些工具能调用 | 注册来源、当前绑定、策略和运行许可共同决定 | 静态清单只列上限，界面只展示 |
| 一次调用的最终结果 | 驱动结算和内核存档 | 执行器返回结果。页面、观察者和重试层不补写成功 |
| 当前工程和会话目标 | 每个 Harness 页面实例的导航逻辑 | 列表、快捷键和远程入口只提交意图 |
| 外部内核的连接与顺序 | 各自的中枢和会话状态 | 页面消费状态，供应商适配只处理自身差异 |

改结构时遵守：

- 保留产品特性裁剪、前端宿主注入、内嵌 codacli、C1–C4 契约、工程租约和单一写队列。Harness 与 Science 单聊已改用[外部内核](./externalKernelDesign.md)，codacli 供其余对话使用。
- 不做大规模目录搬迁、通用事件总线、统一服务容器和整仓异步改造。
- 依赖方向稳定、能独立编译，并且已有两个独立使用者或明确的构建收益时，才拆新 crate。不把产品能力整体下沉到 `codaCore`。
- 纯数据优先移动结构体或函数。跨生命周期、跨产品可选或有多个执行器时，才引入窄接口。不把 `DesktopHost` 的全部方法复制进一个 trait，也不把 feature 枚举放进 `codaCore`。
- 一次迁移最多留一个旧入口转发到新实现，最后一个调用方迁完就删。
- 新增工具不应改驱动，新增日志解析不应改连接生命周期，改账本持久化不应改模型传输。做不到时，先找泄漏的类型或状态。
- [`DesktopHost`](../crates/codaRuntime/src/desktop/mod.rs)、[`Control`](../crates/codaRuntime/src/routes/mod.rs) 和 [`AcpHub`](../crates/codaLocalKernel/src/acp/hub.rs) 仍承担多项职责。新增业务判断放在对应模块，新增工具只传本次需要的目录和操作接口，供应商差异留在适配器。

## 2. 依赖方向

改 `crates/codaRuntime/src` 的顶层模块前，用 `bun run map --deps 模块名` 看谁引用它、它引用谁。不带模块名时列出两两互引和循环。用法见[功能架构地图](./featureMap.md)。

下列引用在改造中切断，现在仍然没有。改代码时避免再加回来：

| 模块 | 已切断的引用 |
| --- | --- |
| `driver` | `plugins`、`builtinTools` |
| `policy` | `tools` |
| `approval` | `plugins` |
| `interactions` | `approval` |
| `steering`、`goal` | `turn` |
| `history` | `goal` |
| `turn` | `dispatch`、`registry` |
| `management`、`groupRoom` | `dispatch`、`desktop` |
| `dispatch` | `desktop` |
| `plugins` | `desktop`、`builtinTools`、`routes` |
| `builtinTools` | `desktop`、`registry`、`harnessToolkit`、`routes` |
| `registry` | `desktop`、`mcpServer`、`science`、`turn`、`routes` |
| `mcpServer` | `registry` |
| `science` | `desktop`、`registry` |
| `memory` | `desktop`、`qqChatMemory`、`routes` |
| `qqChatMemory` | `desktop`、`plugins` |
| `permissionConnector` | `desktop`、`plugins`、`builtinTools` |
| `model` | `memory`、`routes` |
| `media` | `plugins`、`turn`、`routes` |
| `harnessToolkit`、`remoteDesktop` | `routes` |
| `workspaceCollab` | `workspaceToolkit` |

合入时顶层模块之间没有互引，也没有循环。之后又出现 8 对互引（2026-12-27），数目以命令输出为准：

- `kernelToolkit` 与 `browserToolkit`、`harnessToolkit`、`workspaceToolkit`、`routes`。
- `continuity` 与 `desktop`，`deviceScreen` 与 `routes`，`operationBinding` 与 `registry`。
- `desktop` 与 `routes`。`desktop` 引用 `routes` 当时切断过，后来[外部内核的音频转换](../crates/codaRuntime/src/desktop/execution/localKernel/audio.rs)为查找 FFmpeg 又加了回来。

删反向引用不能靠改名、统一门面或隐藏导入，还要看有没有绕道新模块。

## 3. 宿主所有权与停机

### 3.1 谁持有什么

装配根强持有宿主。回调、工具和后台任务只存弱引用，用到时临时借用，借不到就停止。

| 对象 | 持有方 | 必须保留的行为 |
| --- | --- | --- |
| 远端切换与端口回调 | `Control::setRemoteClient` 统一绑定，只弱持有 A2A 服务和[工具包](../crates/codaRuntime/src/routes/toolkits.rs) | 端口已确定时立即通知一次。切到其他电脑时停掉本机 A2A 任务。停服先移除监听，再删工具包的运行文件 |
| 应用操作、远端团队与工具包入口 | [`Binding`](../crates/codaRuntime/src/operationBinding.rs) 只存弱引用，由 [`desktop/operations.rs`](../crates/codaRuntime/src/desktop/operations.rs) 装配 | 先取准入守卫，再取对象。应用操作仍经 `handleVerified`，不设第二条执行路径。团队等待远端网络时只带本次任务配置 |
| 群聊房间 | 分派器里的 [`DesktopEndpoints`](../crates/codaRuntime/src/desktop/reads.rs)，`DesktopHost` 只存弱句柄 | 查询、停服和历史通知不创建房间。附加的只读入口不能关闭原宿主的房间 |
| 媒体任务 | 每个宿主一份 [`MediaTaskEngine`](../crates/codaRuntime/src/media/tasks.rs)，构造时注入，没有进程级实例 | 插件、对话工具和 HTTP 路由共用。`.coda/tasks.json` 只有它写。结果不明时记为待确认，不自动重新提交 |
| 子回合的父执行 | [`desktop/children.rs`](../crates/codaRuntime/src/desktop/children.rs)。普通回合弱持有，独立 MCP 与 A2A 团队自己持有 | 普通回合收尾后，父执行能释放 |
| 活动执行 | 每个宿主一份 [`RunRegistry`](../crates/codaRuntime/src/desktop/runs.rs) | 按登记身份回收，旧任务退出不能删掉同名的新任务 |

宿主没就绪或正在停服时，待审检查和指令装配要报错，不能当成「没有待审项」。只有明确不带控制面的构造才按没有处理。

### 3.2 停机顺序

先用 `closeAdmission` 拒绝新请求，各服务停完后再等已放行的请求退出，见 [`turn/shutdown.rs`](../crates/codaRuntime/src/turn/shutdown.rs)。停机由装配根显式调用，不靠析构代替。

- **桌面**（[`Backend::stop`](../apps/desktop/shell/src/child.rs)）：网关 → 关准入 → 例行任务 → A2A → 媒体 → 远程中枢、外部内核与工具包 → 文档 → 设备屏幕 → 远控 → 分派器 → 外部 MCP 客户端 → 浏览器 → 后台插件 → 插件 → 远端连接 → 手机连接 → 释放宿主对象 → 释放全部租约。分派器报错先记下，后面照常清理。
- **桌面退出方式**：普通退出限时排空 12 秒，另有 3 秒保底。更新换包必须排空完，见 [Windows 退出](./windowsQuitLingeringDesign.md#41-wq1普通退出排空限时与保底退出)。
- **分派器**：停房间 → 等存量请求退出 → 释放房间 → 补完历史写入并清理临时会话。
- **Android**（`MobileHost::shutdown`）：关闭入口和准入 → 取消后台任务 → 远端连接 → A2A → 媒体 → 分派器 → 释放全部租约 → 等任务退出。启动途中被取消时，已经建好的宿主也要停掉，见 [`mobile.rs`](../apps/desktop/shell/src/mobile.rs)。
- **iOS**：宿主随应用进程存续，[桥接层](../apps/ios/src/lib.rs)不做停机排空。
- **群聊**：锁内只取房间快照，在锁外停止和等待。限时等成员结算，超时也要永久关闭写者并报错。有成员在回复或排队时，改名、删除消息和归档返回 409，见[群聊设计](./botGroupChatDesign.md#49-宿主持有与停服)。
- **媒体**：拒收新写入，取消上游等待。已受理的磁盘写入要写完或回滚，超过 3 秒只记警告，继续等。

## 4. Harness 页面与外部内核层

前端包之间的边界见[模块边界](./moduleBoundaries.md)。

### 4.1 切换工程与会话

逻辑在 [`useProjectNavigation.ts`](../packages/harness/src/useProjectNavigation.ts)。

- 每页同时只接受一个切换。同一目标复用正在进行的结果，别的目标提示稍后重试，不排队。
- 结果分已完成、忙碌、已取消和失败。跨窗口调用方不能把「收到请求」当作「已切换」。
- 当前工程只在切换流程里改写。目录用宿主返回的原值，不折叠 Unix 文件名里的反斜杠。
- 外部会话可以预取，预取不改选中项。[旧 Coda 会话](./externalKernelDesign.md#41-旧会话)等在途的历史读取结束。
- 页面卸载时取消进行中的切换。

### 4.2 会话列表

列表、归档、终端和 ACP 会话分别由 [`useSessionProjection.ts`](../packages/harness/src/useSessionProjection.ts)、[`useSessionActions.ts`](../packages/harness/src/useSessionActions.ts)、[`useSessionTerminals.ts`](../packages/harness/src/useSessionTerminals.ts) 和 [`acpSession.ts`](../packages/harness/src/acp/acpSession.ts) 负责。

- 按目录和文件键索引，不从拼接的字符串反解。远端未读另核对主机和工作目录。
- 未读只在列表投影里改。各内核的 store 各管自己的会话。
- 列表只应用宿主两次快照的差异。旧列表只补进度，不恢复已删的行，也不盖掉更新的改名和归档。
- 会话关闭后，迟到的列表和详情不能让它重新出现。主动重开仍然有效。
- 归档、删除和撤销以发起时的目录和文件为准，中途切到别的工程不影响。
- 外部会话的归档记在电脑设置里，与已批准的手机共用。
- 终端续接后改用远端返回的真实会话 ID。结束终端不删会话。
- 页面状态不打包成一个对象传给每个文件。

### 4.3 外部内核层

[`crates/codaLocalKernel`](../crates/codaLocalKernel/readme.md) 由 Harness、Science 单聊和 Bot 单聊共用，不依赖 `coda-harness` 和 `coda-runtime`。宿主能力经 `McpInjector`、`DshModelHost`、`CodexModelHost` 注入，规则见 [Harness 规则](./rules/harness.md#acp-和本地内核)。

- `KernelHub` 把 `agy`、`dsh` 交给 `AcpHub`，把 Codex 交给 `CodexHub`。Codex 用自己的协议，不能当成第三个 ACP 供应商处理。
- 中枢管连接、同会话串行、授权等待、断连广播和停止。页面和供应商适配不另加会话锁。
- [单会话状态](../crates/codaLocalKernel/src/acp/hub/session.rs)只接受当前连接的更新。回执只结算对应的回合，重开的同名会话不继承旧回执。
- 供应商差异放在 [`AcpVendor`](../crates/codaLocalKernel/src/acp/vendor.rs) 和各自的日志解析里。加一种日志格式，不应改到其他供应商、路由或页面。
- 记录不完整、探测超时或缺少时间时照实降级，不当成空历史。[`dsh` 日志](../crates/codaLocalKernel/src/acp/dshLog/locator.rs)没找到时不缓存，下次重查。

## 5. 工具、审批与内核

### 5.1 四个问题分开回答

| 问题 | 看哪里 | 不能据此推断 |
| --- | --- | --- |
| 哪些名字属于产品 | [`reservedPluginNames`](../packages/bot/src/index.ts)，导出为 [`builtinNames.json`](../packages/bot/data/builtinNames.json) | 当前产品一定有这个工具 |
| 当前构建能实现什么 | [内置工具注册表](../crates/codaRuntime/src/builtinTools/mod.rs)、编译特性和执行器 | 当前用户或来源一定看得到 |
| 这一回合看得到什么 | [工具目录](../crates/codaRuntime/src/desktop/catalog.rs)，取模块启用、绑定、入口和配置的交集 | 已经获准调用 |
| 这一次能不能执行 | `reviewToolCall()`、[审批](../crates/codaRuntime/src/approval/mod.rs)、真实执行器和当前租约 | 卡片、标签或模型给出的同名字段能授权 |

### 5.2 改工具时要保留

- **保留名**：改名或退役后，在仓库根运行 `node packages/bot/exportBuiltinNames.ts`，由 [`build.rs`](../crates/codaRuntime/build.rs) 内嵌。外部源码用了保留名就拒绝安装，强制也不行。已有的同名自定义工具不自动迁移，主人可以卸载。保留名不代表发行身份或授权，清单的排序也不能用来排模型看到的工具。
- **执行器**：一个名字只绑定一个执行器，[重名时拒绝新绑定](../crates/codaRuntime/src/desktop/catalog/register.rs)。
- **可见范围**：普通回合可以展开工具组，团队成员受白名单限制，临时会话[单独选择](../crates/codaRuntime/src/desktop/catalog/selection.rs)，群聊用房间打开时确定的 Bot 目录。`harnessRemote` 不进对外 MCP 的[通用清单](../crates/codaRuntime/src/registry/discovery.rs)，只经[远程工具包](../crates/codaRuntime/src/harnessToolkit/mod.rs)授权开放。
- **对外 MCP 的目标**：取自本次请求，[核对页面、目录、画布和租约](../crates/codaRuntime/src/registry/mcpTarget.rs)。页面已切走就报错。协作空间可以没有工程。
- **文件策略**：执行前取当前快照，经 [`asPolicy()`](../crates/codaRuntime/src/files/mod.rs) 借用。
- **主人确认**：非空的 [`OwnerApproval`](../crates/codaRuntime/src/approval/capabilities.rs) 只由审批模块签发，零能力凭据不能授予能力。不为省一条引用放宽构造权限。插件授权绑定制品摘要和版本，变了就[退回空能力](../crates/codaRuntime/src/plugins/grant.rs)。
- **策略类型**：[`policy/dto.rs`](../crates/codaRuntime/src/policy/dto.rs) 只放序列化类型，不反过来引用工具注册和绑定。
- **`localDesktopPage`**：只由分派器在确认是本机主人的桌面页面后设置，普通构造和后台请求都为否。Bot 单聊用外部内核、主窗口领取工作台调用时会检查它，别处不能设置。

### 5.3 内核边界

- 策略、工作区、租约、取消和工具来源由宿主决定，不下放给 codacli。
- 会话追加要核对期望叶和主件摘要，单会话上限 128 MiB。
- 派发前先写 `codaToolStart`。没拿到权威回执就记 `unknown`。占位结果不能证明没执行或已成功，主人核实前不自动重放，见[中断后的核实与恢复](./sessionGoalDesign.md#35-中断后的核实与恢复)。
- 模型传输只在还没输出任何内容时自动重试，最多 3 次。工具执行不进重试。
- 两项读取并发执行的优化已在 2026-12-26 随 Harness 的内置内核移除。[内核适配](../crates/codaKernel/src/media.rs)里的接口还在，桌面宿主没有启用。

## 6. 业务状态归属

| 状态 | 归属 | 必须保留的行为 |
| --- | --- | --- |
| 请求类型 | [`request.rs`](../crates/codaRuntime/src/request.rs) | 由入口构造。回合、管理操作和群聊直接用，不经 `dispatch` |
| 身份与启用状态 | [`botIdentity.rs`](../crates/codaRuntime/src/botIdentity.rs)、[`productState.rs`](../crates/codaRuntime/src/productState.rs) | 工具发现、执行和工具包共用同一份判断。界面隐藏不等于后端停用 |
| 设置 | [`settings.rs`](../crates/codaRuntime/src/settings.rs) 的 `SettingsStore` | 读、改、写在写队列内一次完成，不在锁外读出整份旧配置再写回。启动时的旧配置迁移也先取同一把写锁 |
| 用量 | [`usage.rs`](../crates/codaRuntime/src/usage.rs)、[`pricing.rs`](../crates/codaRuntime/src/pricing.rs) | 账本损坏时报错，不覆盖。缺价格记为未计价，不当作零元。记账在后台排队写入 |
| 记忆与向量 | [`memory/embedding.rs`](../crates/codaRuntime/src/memory/embedding.rs) 决定启用、降级和补索引，[`model/embedding.rs`](../crates/codaRuntime/src/model/embedding.rs) 只提供绑定好的模型 | 远端连接不能用本机的自定义向量模型。补索引前后都核对租约 |
| 远控 | [`remoteDesktop`](../crates/codaRuntime/src/remoteDesktop) | 设备标识和窗口激活由控制路由注入 |
| 插件元数据 | [`plugins/metadata.rs`](../crates/codaRuntime/src/plugins/metadata.rs) | 安装和管理路由共用一份解析。解析成功不等于获准运行 |
| 入站消息的接收者 | [`bot/inbound.rs`](../crates/codaRuntime/src/bot/inbound.rs) | 续跑只回原会话。原 Coda 被删或变成群聊时终止，不改投 |
| 研讨记录 | [`routes/science/sessions.rs`](../crates/codaRuntime/src/routes/science/sessions.rs) | 保存时核对文件版本。冲突、超限或写入失败时保留原件，发 `SESSION_SAVE_FAILED`，不发成功结束。合并规则见[科研设计](./scienceDesign.md#42-锁并发与轻量混合检索底座) |

已知限制：圆桌记录和统一历史分两次写入，第二次失败时第一次可能已经落盘。

## 7. 性能

### 累计性能实测

改造前固定在 `e2fa8ad4`，改造后固定在 `5151b9bb`，两端包含同一批上游更新。每格是中位数 / P95，P95 用最近秩法，百分比按未取整的中位数算。各行计时范围不同，不能相加。数字只对应这两个提交。

| 场景 | 改造前 | 改造后 | 中位数变化 | 每版次数 |
| --- | ---: | ---: | ---: | ---: |
| 会话标题更新（ms） | 0.16540 / 0.27380 | 0.02340 / 0.03880 | -85.85% | 960 |
| 单行改名（ms） | 0.17350 / 0.25570 | 0.03140 / 0.05080 | -81.90% | 960 |
| 刷新后改名（ms） | 0.21975 / 0.35150 | 0.04620 / 0.09250 | -78.98% | 960 |
| 进程启动至宿主就绪（ms） | 141.38 / 154.63 | 139.88 / 151.10 | -1.06% | 30 |
| 首次工具列举（ms） | 73.41 / 83.08 | 70.24 / 78.16 | -4.33% | 30 |
| 就绪工作集（MiB） | 29.31 / 29.41 | 28.31 / 28.45 | -3.43% | 30 |
| 就绪私有内存（MiB） | 10.04 / 10.30 | 9.81 / 10.01 | -2.33% | 30 |
| 就绪前峰值工作集（MiB） | 30.12 / 30.23 | 28.66 / 28.76 | -4.83% | 30 |
| MCP 列举，空设置（ms） | 19.51 / 22.79 | 16.48 / 19.23 | -15.55% | 180 |
| MCP 列举，大设置（ms） | 22.90 / 26.69 | 18.40 / 22.76 | -19.65% | 180 |
| MCP 读取，空设置（ms） | 92.51 / 103.09 | 88.92 / 98.27 | -3.88% | 180 |
| MCP 读取，大设置（ms） | 99.56 / 114.25 | 93.25 / 108.42 | -6.34% | 180 |
| DSH 新会话定位（ms） | 100.72 / 112.94 | 16.82 / 18.94 | -83.30% | 48 |
| DSH 已命中路径（ms） | 9.17 / 10.71 | 9.30 / 12.22 | +1.40% | 180 |
| DSH 全部缺失（ms） | 171.39 / 188.57 | 4.79 / 5.66 | -97.21% | 60 |

- **启动与内存**：Windows x64、Rust 1.100.0、关闭调试符号的开发构建、应用版本 0.2.7。轮换顺序，每版启动 30 个新进程。从创建进程计到初始化临时目录、记忆库和宿主并列出第一份工具清单。两版都关闭媒体生成插件，核对相同的 91 个工具和顺序。改造后只在 16 对启动样本中更快，启动按持平看待。就绪工作集在 30 对中都更小。这个场景关闭宿主后，改造前插件和记忆库各剩一份强引用，改造后都归零。
- **历史与工具**：交替 12 轮，每轮用新进程。MCP 的两种设置为 2 字节和 72,000 字节，预热后各列举和读取 15 次。DSH 从 32 个工程、128 个候选中取前 10 条，每轮测 4 批新 ID、15 次已定位和 5 次全部缺失。已命中路径只有 5 轮更快，P95 从 10.71 ms 升到 12.22 ms，尾部延迟仍需关注。没有覆盖真实 CLI 的活跃会话合并。
- **侧栏**：Bun 1.4.0、Vue 3.5.42，1,000 条会话，12 轮，每轮预热 24 次、计时 80 次。只计从收到宿主通知到同步读出左栏和标题的时间，不含网络、绘制和模型响应。
- **编译**：Windows x64，独立 Harness 桌面版，8 个任务，增量编译，每次清理四个包。只有两对完整样本，中位数从 159.25 秒降到 139.13 秒（-12.6%）。样本太少，不能认定会稳定提速。
- **没有测**：WebView 可交互时间、完整界面内存、模型首字延迟，以及 Windows 以外的平台。

不能只看内存占用判断对象已经释放。没测到收益前，不把拆 crate 当成性能结论。

## 8. 待验收

| 场景 | 要验什么 | 出现这些就不放行 |
| --- | --- | --- |
| 同进程启停 | Android 首轮建议启停 20 次，穿插启动取消、首次打开群聊前退出、旧回调晚到。桌面验普通退出与更新换包。两端都验端口变化和切换电脑 | 旧实例还能提交、抢写端口文件或影响新实例 |
| 停服 | 停服时还在跑的工具，还有待审改动的工作区 | 把停服当成没有待审项 |
| 群聊 | 发送与关闭同时发生，成员执行中退出、超时后迟到、关闭时改名、再次打开同一房间 | 停服后新建房间、旧写者晚写、活动会话被覆盖、出现第二个写者 |
| 工程与历史 | 切换途中再点别的工程、A→B→A、取消离开、预取晚回、分屏、独立窗口、窄屏、未保存编辑、跨窗口导航、外部终端 | 选错会话、残留意图、草稿丢失、跨工程未读、重复订阅 |
| 外部内核 | 各内核和远程终端分别验首次进入、重开、同 ID 切换、运行中断连、历史分页、关闭和进程退出 | 启动不需要的进程、历史串台、旧通知污染、重复授权卡、残留子进程 |
| 授权与工具 | 同名非内置工具、只读裁剪、停用模块、退役 ID，第三方插件安装、更新、换版本和撤回授权。对照本机、配对、接力和后台调用 | 多出工具、权限变大、确认次数变化、绕过待审指令、失租后继续执行 |
| 会话恢复 | 在意图已写、派发已记、结果未写、结果已落盘四处中断。写入冲突、超窗、追加失败、分叉和目标续跑 | 重复执行、凭占位结果解除核实、改到其他分支、重复计费、静默吞错 |
| 媒体 | Android 同进程重启、真实大文件、长时间磁盘阻塞、旧任务恢复查询和取消 | 重新触发付费生成、双写 |
| 设置与用量 | 连续改两个设置键、真实节点卸载及并发变更、跨日计量、损坏账本、未定价用量 | 旧配置覆盖、把未知价格显示成免费 |
| 记忆与远控 | 自定义向量模型、账号切换、缓存与失租、历史目录、远控换屏 | 主机身份前后不一致、远端用到本机的自定义向量模型 |
| 各独立产品 | 旧安装和更新，自定义工具名与保留名冲突 | 静默覆盖或改名 |

相关进度另见[外部内核分期](./externalKernelDesign.md#10-分期与验收)、[内核层进展](../crates/codaLocalKernel/readme.md#进展与待验收)、[群聊现状](./botGroupChatDesign.md#7-v1-落地现状)和 [Windows 退出未覆盖项](./windowsQuitLingeringDesign.md#53-已知限制与未覆盖项)。

## 9. 改动与回退约定

- 一次提交只做一次行为修正或一次等价迁移，方便单独撤回。
- 迁移期不双写会话、任务、账本和设置。只读计算可以离线对照，写入和外部动作只走一条路径。
- 出问题先停受影响的新请求，保留原始记录，再按相反的依赖顺序撤回。涉及未决写入时，先冻结新动作并核对回执，不同时运行新旧宿主。
- 已经发生的外部操作要核实，不靠重跑恢复。
- 不用真实用户数据做断电或回退实验。没有观察证据就标为未验证。
- 不在业务仓为此新增测试专用导出、自检脚本或发布门禁。
- 默认工作区检查不能代替独立产品构建。按改动范围编译，例如 `cargo check --locked -p coda-desktop --no-default-features --features product-harness`，另有 `product-bot`、`product-work` 和 `product-science`。
