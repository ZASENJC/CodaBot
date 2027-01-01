# `coda-local-kernel`（`crates/codaLocalKernel`）

`manifest.rs` 将[内置 dsh 版本表](./src/acp/dsh.rs)与有效签名规则合并，向安装、连接和会话执行提供同一份判断。受管 dsh 安装和实际连接共用 ACP 握手版本检查。

[内核更新与兼容](../../docs/kernelCompatibility.md)在 `compatibility.rs` 汇总本版本的实际连接状态，在 `kernels` 判断原安装来源，Claude Code 与 Grok Build 的版本探测也供暂存安装检查使用。

[Rust 核心](../readme.md) · [Cargo 清单](./Cargo.toml) · [开发白皮书](../../docs/developerWhitepaper.md)

专用适配器 `src/acp/claude.rs` 在 Rust 中转换官方 CLI 的双向 stream-json，按会话传入计划模式和 Chrome 选项。未首发的同连接草稿可刷新工具授权，历史图片按附件回放，关闭时结算在途提示词。见[本机 Claude Code](../../docs/harnessAcpDesign.md#本机-claude-code)。

本机外部内核接入：官方 Antigravity（`agy acp`）、DeepSeek Harness（`dsh --profile acp`）与 Codex（`codex app-server --stdio`）的探测、安装、进程、会话、额度与事件流。另有 Harness 专用的 [Claude Code](../../docs/harnessAcpDesign.md#本机-claude-code) 与 [Grok Build](../../docs/harnessAcpDesign.md#grok-build)。各产品按[内核范围](../../docs/rules/products.md#内核)复用适配器。由 `crates/codaRuntime` 的 `localKernel` Cargo feature 链接，`harness` 与 `science` 都会打开它，独立 Science App 因此不带 SSH 和同步代码。

设计见[外部内核](../../docs/externalKernelDesign.md)、[ACP](../../docs/harnessAcpDesign.md)、[dsh](../../docs/harnessDshDesign.md)、[Codex](../../docs/harnessCodexDesign.md)、[本机内核管理](../../docs/harnessKernelManagerDesign.md)与 [Bot 单聊](../../docs/botLocalKernelsDesign.md)，规则见 [Harness 规则](../../docs/rules/harness.md#acp-和本地内核)。

## 边界

- 只启动用户自己装的，或经主人确认由 Coda 安装的程序。不改程序，不碰内核的凭据，登录走各自的官方流程。
- 不依赖 `coda-harness` 和 `coda-runtime`。要宿主做的事都经接口注入：工具包 `McpInjector`、dsh 模型桥 `DshModelHost`、Codex 模型桥 `CodexModelHost`、Grok Build 模型桥 `GrokModelHost`。
- 不判断请求来源。本机守卫、手机签名和待审改动的拦截都在 `coda-runtime` 的路由里。
- 远程主机上的原版 TUI 不在这里，见 [codaHarness](../codaHarness/readme.md)。

## 对外接口

[会话归属](./src/history.rs)按内核和会话编号记录 Harness 更换位置前后的目录。原生列表中未登记的会话需由内核提供原目录和迁移前的时间依据。优先使用创建时间，必要时按已有转录、日志或更新时间核对。无法确认归属时保留在原目录。重新打开的会话使用新工程目录。Claude 模型桥续接时只导入对应会话的转录，以最后写过的那份为准，工程配置仍按目录隔离。Codex 原目录的进程在更换位置后退出，放开线程的写锁。[换目录续接](./src/acp/hub/carry.rs)处理只认原目录的 `dsh` 与 Grok Build：用内核的分叉在新目录派生会话，记下新旧编号。

| 入口 | 用途 |
| --- | --- |
| `acp::KernelHub` | 按内核分派到 `AcpHub`（`agy`、`dsh`、`grok`、通用 ACP）或 `CodexHub`。会话的新建、打开、发送、停止、答复、分叉与关闭都从这里走 |
| [`GrokVendor`](./src/acp/grok.rs) | 本机 Grok Build 的探测、登录、[原生历史重开](./src/acp/hub.rs)、[Coda 模型与历史](./src/acp/grok/models.rs)、会话模式、工具事件、提问与计划审批，供桌面 Harness 与可信接力使用 |
| [`GenericVendor`](./src/acp/generic.rs) | 桌面 Harness 通过宿主登记的可执行程序和参数连接标准 ACP，按内核独立管理连接与回放能力。授权和提问只接收会话当前连接的请求。范围见[通用 ACP 内核](../../docs/harnessKernelManagerDesign.md#通用-acp-内核) |
| `KernelHub::openStream` / `openSessionStream` | 前者给 Harness 页面，看不到 Science 的会话；后者只收一个会话的事件，Science 单聊与联调来信用它跟到回合结束 |
| `KernelHub::holdAsk` / `holdAt` / `releaseAsk` / `held` | 投递前核对原生权限，处理期间锁住档位 |
| `KernelHub::setToolAccess` / `toolsFull` | 选择或读取当前 Harness 主会话的 [Coda 工具授权](../../docs/permissionCenterDesign.md) |
| `KernelHub::accessLevel` / `sessionByGrant` / `sessionTainted` / `taintSession` | 会话工具包使用：会话现在的权限档位、工具包授权属于哪个会话、会话是否读过不可信内容 |
| `KernelHub::title` / `lastingId` | 会话现在的标题；应用重启后仍有效的编号，不变时为空（Codex 新会话先用草稿编号，重启后按线程 ID 找） |
| `scope::SessionScope` | 会话属于 Harness 还是 Science，由宿主给出，页面不能设置。两边共用进程、设置和登录，工具包、权限预设与事件流分开。工作流的子会话用 `SessionScope::step` 标明只读或可写，之后按默认归属打开也由中枢按名单补回 |
| `acp::McpInjector` / `InjectOptions` | 会话打开前向宿主领取工具包，关闭或断开时吊销 |
| `validateCodingDirectory` | 校验工程目录并返回规范化路径，兼容 WSL UNC |

`AcpHub` 与 `CodexHub` 的 `forBot` 入口供 [Bot 单聊](../../docs/botLocalKernelsDesign.md#启动和续接)使用，按回合独立装配，与 Harness、Science 的会话互不可见。单聊无需回放页面历史，只接受已认证且在实时目录里的 Codex 原生模型或当前可用的 Coda 桥接模型，附件能力见[输入矩阵](../../docs/botLocalKernelsDesign.md#附件输入)。

## 目录

- `src/steps.rs`：工作流子会话的名单，存 `dshStepSessions.json` 与 `codexStepSessions.json`，最多 512 个，写不进磁盘就不新建。名单里的不进会话列表，不带会话工具包，只读的一个工具包都不带。
- `src/scope.rs` 维护会话归属、只读步骤与派发约束。普通会话由内核和用户决定模式。
- `src/action.rs`：内核操作的参数与结果（`KernelAction`），与共享契约逐项对应。
- `src/parts.rs`：两个中枢共用的展示片段：标题、失败提示、计划模式选项、提问表单、子代理与后台任务的动作和结局。
- `src/acp/`（外部 ACP 内核中枢，按供应商实例化：接入 `agy acp`、`dsh --profile acp` 与 `grok agent stdio`，`dsh` 的 Coda 模型经模型路由插件与本机模型桥接入，详见 [`docs/harnessAcpDesign.md`](../../docs/harnessAcpDesign.md)、[`docs/harnessDshDesign.md`](../../docs/harnessDshDesign.md)）：`AcpHub` 为应用级常驻入口，一个供应商一个中枢（`AcpHub::new(harnessDir, clientVersion, vendor)`，连接池、会话表、权限回执与事件流各自独立，持久化文件按供应商分开：`agy` 沿用 `acp*.json`，`dsh` 用 `dsh*.json`），供 `crates/codaRuntime` 的 `/api/harness/acp/*` 18 条严格本机路由按查询参数 `vendor` 选中调用。严守合规红线 `C-1`～`C-6`：
  - `vendor.rs`：供应商接口 `AcpVendor`（探测 `probe`、启动描述 `launch` → `LaunchSpec`、进程结束清理 `released`、启动时清扫残留临时文件 `sweepStale`、插件事件接收器 `setPluginSink`、模型桥宿主 `modelHost`、能力声明 `VendorFeatures`、会话模式对应的权限档位 `modeLevel`，另有专属设置更新 `applyVendorSettings`、可选会话元数据 `sessionMeta`、设置路径、预览参数、需重启的设置变更与额度查询）与 `AcpVendorId`（三个专用类型及 `Generic`，`key()` 给出具体登记标识）；中枢里所有供应商专属行为（认证、额度、分叉、提问、旧版模式、启动参数）都经它或按 `features()` 判断，不支持的操作返回 `404 ACP_UNSUPPORTED`；`clientInfo.name` 也在此（缺省 `Coda Harness`，独立 Science App 经 `setClientName` 报 `Coda for Science`）。
  - `mod.rs` / `api.rs`：`AcpHub`、`KernelHub`（统一分派 `Acp(Arc<AcpHub>)` 与 `Codex(Arc<CodexHub>)`）、`AcpError`、`BrowserActivitySink` 与前后端共享序列化类型（与 `packages/contracts/src/harnessAcp.ts` 逐字段对应，含 `AcpSessionDetail` 与 `acp.session.updated` 的可选 `browserSessionId` 用于联动受控浏览器预览，以及 `AcpAuthResponse` 的可选 `authUrl` / `userCode` / `verificationUrl`）。在 `available_commands_update` 中，命令名称、描述和可选的 `input.hint` 经映射传给输入框。
  - `agy.rs`：探测本机已安装的官方 `agy` 可执行文件，Linux 经 `coda_core::linuxEnv::augmentedPath` 补全用户工具目录、校验 `agy --version` / `agy acp --help`（同时探测是否支持 `--process-per-session`）并按需执行公开子命令 `agy usage --json` 读取账号额度；公开参数白名单构造（`acp`、`usage`、`--json`、工作区连接在支持时附加 `--process-per-session`（`control` 连接保持单进程）、可选 `--sandbox`；默认绝不附 `--dangerously-skip-permissions`，只在主人开启「完全访问」并确认后附加，`A-D12`；禁传内部旗标）；包装成 `AgyVendor`（能力：回放、追加输入、模式、计划、提问、分叉、额度、认证均有，无日志投影）。
  - `process.rs`：复用 `coda_core::supervisor::processGroup`（Unix 守护进程组 / Windows Job Object）托管子进程与有界 `stderr` 环形缓冲，`shutdown` 关闭 `stdin` 后提供约 2 秒优雅退出宽限，Linux 仍在运行时发送 `SIGTERM` 并再等最多 1.5 秒，随后清理进程组 / Job Object 并回收工作线程；子进程按供应商的 `LaunchSpec`（程序、参数、仅追加给该进程的环境变量）启动，临时 `cleanup` 文件清理与 `released` 交还由 `hub.rs` 负责。
  - `dsh.rs`：DeepSeek Harness 供应商 `DshVendor`：设置路径优先，否则在 `PATH` 与常见 npm 全局目录里探测 `dsh`（Windows 只认 npm 的标准 `dsh.cmd` 垫片，解析出 `node.exe` 与 `bin.js` 后以参数数组直接启动、不经 `cmd.exe`），`dsh --version` 核对版本表 `supportedDshVersions`（不在表内中枢拒绝启动，`409 DSH_VERSION_UNSUPPORTED`），以 `dsh --profile acp` 启动，只追加 `DSH_TELEMETRY_DISABLED=1`、补全的 `PATH` 和加载插件时的联网搜索来源（不改 `DSH_HOME`、不传权限相关环境变量），无工程目录的管理连接在 `<harnessDir>/dsh/control` 空目录里运行；没有历史回放、账号额度和认证流程（认证态恒为已认证），其余能力与内核操作见 `features()`；只有路径变化才重启。工程连接有模型桥宿主（`setModelHost`）时：启动前 `register` 登记，把内嵌的插件（`assets/dsh/` 下的模型路由 `codaModelRouter.mjs` 与会话操作 `codaSession.mjs`）写进 `<harnessDir>/dsh/codaModelRouter-<内容哈希前 16 位>/`（只读，同一内容复用），再写覆盖层 `<harnessDir>/dsh/<uuid>.patch.yml`（`0600`，内含一次性引导令牌；`insert` 插件 `coda-model-router` 与 `dsh` 自带的提问工具，目录里有支持图片的模型时再替换 `acp` 行的默认模型），以 `--patch <覆盖层>` 启动（展示参数不含覆盖层路径）；覆盖层在 `initialize` 完成后由中枢删除，中枢构造时清扫遗留的 `*.patch.yml`，进程退出时 `released` 吊销登记。管理连接、没有宿主或登记 / 写文件失败时 `dsh` 照常启动、不加载插件。插件的 `readonly` 确认档给工作流的只读步骤用：命令只在只读沙箱里跑，写文件、申请更宽的沙箱、主人自己接的 MCP 和以后才做的事直接拒绝，不问主人。
  - `dshHost.rs`：`dsh` 模型路由插件的宿主接口（`DshModelHost`：登记 `register`、吊销 `revoke`、让插件执行会话操作与切换权限预设 `call`、要求重算目录 `refreshCatalog`、把会话记着的旧编号对回现在的条目 `currentModel`；`DshTicket` 与插件事件 `DshPluginEvent`，其中 `Live` 是插件转述的实时生成分片 `DshLiveEvent`，`Session` 是会话里发生的事，`Retry` 是模型桥正在重试），实现在 `crates/codaRuntime` 的本机模型桥，本 crate 不反向依赖、也不接触模型凭据。
  - `dshRouter.rs`：模型路由插件在一个 `dsh` 进程上的状态（模型桥登记号 -> 进程）：连接状态（`pending` / `connected` / `notLoaded` / `disabled`）、两条路由的注册结果（撞名即 `collision`）与目录摘要、权限预设表与各会话当前预设，以及把预设表合成为会话「权限」模式项；纯数据转换，锁与广播在 `hub.rs`。
  - `dshView.rs`：把 `dsh` 的内容换成页面看的样子，实时会话与日志共用：按工具名与参数补上标题、类型、文件和改动，命令结果、自己开始新一轮的缘由与失败原因换成提示文字。
  - `hub/dshSession.rs`、`hub/dshActions.rs`：前者把插件上报的事（自己接着跑的回合、子代理与后台任务、提问与计划、目标、压缩、斜线命令）投影进会话，后者经插件执行内核操作。[会话插件](./assets/dsh/codaSession.mjs)按内核提供的接口分叉，详见 [dsh 设计 §12.7](../../docs/harnessDshDesign.md)。
  - `live.rs`：`dsh` 实时预览对账（设计 `docs/harnessDshDesign.md` §12.6）：每个会话一条「还没定稿的尾巴」，接收插件经模型桥转述的生成分片（尝试号过滤迟到分片），ACP 定稿到达时按消息 ID 或首块吻合认领：一致则原地转正（`acp.live.commit`，不再重复下发正文与思考）、实时只到一部分则转正后补后缀、对不上或生成作废 / 回合结束 / 定稿工具调用到达则撤回（`acp.live.drop`）；会话快照带 `live`。纯状态与转换，锁与广播在 `hub.rs`。
  - `stream.rs`：事件流。整个中枢一条给 Harness 页面，单个会话一条给 Science 与宿主代发的回合；流排满即摘掉，让页面重连对齐。
  - `agyLog.rs`：只读本机 Antigravity 转录。快速探测和时间补齐共用一个有界扫描器，未确认存在对话时保留原 RPC 探测。时间按角色和文本对齐，只补缺失时间，最后用回放前的已有时间补缺。
  - `timestamp.rs`：ACP 更新事件与两种日志共用的毫秒时间解析，不依赖 Hub。`prompt.rs` 负责附件的工作区边界、大小与 MIME 校验，投影为 ACP 内容块和展示附件。
  - `dshLog.rs`：只读 `<DSH_HOME>/sessions/*/<sessionId>/session.v4.jsonl.zstd`（`DSH_HOME` 缺省 `~/.dsh`，绝不碰凭据与档位配置），流式解压、逐行宽容解析：会话摘要（有无对话、标题、更新时间，按路径 + 修改时间 + 大小缓存）与消息投影（真实提问、助手思考 / 文本 / 工具调用及其结果与 Diff、计划、斜线命令、压缩、子代理、自己开始新一轮的缘由、中断与出错提示；头行版本不是 4 时只给一条不支持提示）；`dsh` 没有 `session/load` 回放，`hub.rs` 经管理连接 `session/list` 翻页取候选，筛选本工程可见的会话摘要后交给 `dshLog.rs`。后者在同一阻塞任务内按日志去重、过滤空会话、合并活动摘要并截取分页。[日志定位](./src/acp/dshLog/locator.rs) 按数据根隔离命中路径。每批只核对一次根目录，每次读取仍复核文件指纹。批量结果按输入位置排列，至多枚举一次工程根。迟到的查询不会覆盖另一批刚补上的路径。查不到时下次仍会重新查找。有标题的运行中会话无须再解压日志。打开旧会话时在 `session/resume` 前读取日志，续接成功后填入消息。
  - `protocol.rs`：ACP v1 双向异步 JSON-RPC 2.0 传输（支持并发 `session/prompt` Steering、通知流与反向 RPC `session/request_permission` / 提问答复）。`initialize` 只声明表单提问能力 `clientCapabilities.elicitation.form`，`agy` 据此把 ask_question 发成 `elicitation/create` 表单（带 `sessionId`、`toolCallId` 与 `requestedSchema`）；其他提问模式回 `-32602`，没有 `sessionId` 的请求级提问直接回 `cancel`。回复与通知走同一条入站通道按到达顺序交付，等待方拿到回复时之前的通知都已处理完；`request()` 先编码报文、在 `pending` 互斥锁内原子校验连接未关闭再登记等待者，并配局部 `Drop` 守卫清理发送失败、超时或取消请求，防止连接关闭竞态挂死。
  - `mapper.rs`：解析实测 `agy` 的 `initialize`（含 `promptCapabilities.audio`、`sessionCapabilities.fork` / `additionalDirectories` / `auth.logout` / `autoReview` 与 `_meta.antigravity.systemPrompt.append` 能力）、`session/{list,new,load,fork,set_config_option}`、`session/update`（含 `plan` / `plan_update` / `plan_removed`、`usage_update` 上下文窗口、`config_option_update`、`current_mode_update`、`available_commands_update`、`agent_message_chunk` 富媒体与资源链接、`tool_call` 中的 `update_steps` / `update_focus` 提取、Diff、含行号的 `locationDetails`、图片/音频富媒体、`resourceLinks`、`terminalIds` 与回合用量）及百分号编码路径；`agy` 只给旧版 `modes` 时合成为模式配置项（切换走 `session/set_mode`）；配置项的 ACP 分组选项（`{ group, name, options }`）展平为带 `group` / `groupName` 的子项（`dsh` 模型按路由分组）。
  - `hub.rs`：`AcpHub` 本体。按工程筛选会话，按需生成前端历史快照。列表按批次复用目录规范化结果。锁、连接与广播仍由中枢持有，[单会话状态](./src/acp/hub/session.rs) 负责消息、工具回执、实时片段和早到配置的投影，回放只更新内存记录。每轮首条用户消息的 UUID 标识这批在途输入，追加输入共享其计数。回执只结算匹配的回合，关闭后重开同名会话不会继承前一次的回执。回合开始和断连收尾按同一顺序变更状态并广播，磁盘写入与授权吊销留在排序锁外。等待 `session/prompt` 回执时不持有会话加载锁。载入请求发出前绑定接收通知的连接，回放和后续增量只接受当前连接的更新。反重力探测复用与会话归属规则见[内核接入设计](../../docs/harnessAcpDesign.md)。
    - 连接池：按规范化工程目录各起一个 `cwd` 绑定到该目录的受管子进程；本机 `agy` 支持时工程连接加 `--process-per-session`，每条会话独占自己的 `mcpServers` stdio 实例，避免同工程多会话因令牌不同触发 `coda-browser_<8hex>` 改名与 stdio 子进程堆积；同工程空闲会话 worker 超过 `maxWarmSessionsPerWorkspace = 4` 时回收最久未访问的（吊销其工具包授权，内存 `messages` 保留供即点即看）。`dsh` 与 Codex 的每个会话各带几个工具包进程，全部工程合计最多留 `maxWarmSessions = 6` 个空闲会话在内核里：多出来的先卸下最久没用的，会话内容照常显示，再用时自动接回；正在运行、有后台任务、目标、待办卡片或来信的不卸，`dsh` 开着完全访问或计划模式的也不卸。无目录的 `status` / `authenticate` / `listSessions` 优先复用活跃工程连接，没有时才用 `control` 连接，工程连接就绪且无在途借用后退休它；`spawnConnected` 在 `initialize` 完成前由 `SpawnGuard`（`Drop` 守卫）兜底同步释放覆盖层与模型桥登记并异步关闭子进程；单个工程进程意外退出或 `disconnectAll` 全量断连时都会撤回未定稿实时预览、清理待决卡片、吊销授权并为进行中会话广播 `ACP_EXITED` 回合结束；建连、新事件流订阅与 `session/{new,load}` 更新认证态 / 档位时广播 `acp.status`。
    - 会话：`status(false)` 轻量探测不拉起常驻进程；`openSession`、`ensureSessionReady` 与 `closeSession` 按 `sessionId` 持有异步互斥锁串行载入与关闭，防止并发重复回放、授权覆盖与 `dsh` `session/close` 竞态；官方 `auth/logout` 与 `session/fork`；`handleSessionUpdate` 不再为未知或已关闭会话在 `sessions` 中新建幽灵条目，仅在当前连接有在途 `session/new` / `session/fork` 时将初始化/配置类通知暂存至有界 `earlyUpdates` 并在创建或分叉落表时原子合并（含 `config_option_update`、`current_mode_update`、`commands`、`usage_update`、`plan` 与 `title`）；`session/load` 回放捕获（含任务清单与焦点重建）。消息时间取 ACP 事件里的 `timestamp` / `createdAt` / `_meta` 时间戳，实时回合没有时用当前时间，回放没有时记 0 不伪造；`agy` 回放缺时间时只读本机非凭据 `brain/<sessionId>/.system_generated/logs/transcript.jsonl` 的 `USER_INPUT` / `PLANNER_RESPONSE` / `ERROR_MESSAGE` 轮次时间补齐（严格校验 `sessionId` 防路径穿越）。
    - 附件与交互：图片 / 音频与工作区文件附件边界校验（二进制经 `resource.blob`，上限 10 MiB）、待决权限 / 提问挂起回执、单条多路复用 NDJSON 事件流（含 `acp.turn.part` 富媒体；每条流排队上限 4096 行，排满即摘掉该流让页面重连对齐，不悄悄丢帧）、回合结束后仍有非守护后台命令或 `agy` 接着输出时的后台运行态 `background`（规则见设计 §4.3）。
    - 落盘（凭据零接触）：`<data>/harness/acpSettings.json`（`agyPath`、`sandbox`、`remoteToolkit`、`workspaceToolkit`、`codaBrowserOptIn`、`memoryToolkit`、`sessionToolkit`、`fullAccess` 与记住的会话模式 `mode`，`A-D12`）、`acpSessions.json` 与用户移除隐藏名单 `acpHiddenSessions.json`；`dsh` 中枢对应 `dsh*.json`。
    - 工具包注入：会话建立与载入时经 `McpInjector`（`inject.rs`，由 `coda-runtime` 实现）在 `mcpServers` 注入 stdio 条目，会话结束吊销授权。Harness 专用内核按开关带远程、协作空间、受控浏览器、工程记忆与会话工具包，[受控浏览器](../../docs/browserUseDesign.md#37-会话模型与高层浏览器任务委派)默认按需使用，Science 会话带论文工具包、工程记忆与受控浏览器；`setBrowserSink` 接收受控浏览器活跃回调，更新父会话 `browserSessionId` 并广播 `acp.session.updated`（子代理间接操作 `coda-browser` 时前端照样联动内嵌预览与右侧边栏）；污点会话的权限请求带 `tainted` 并去掉 `allow_always` 类选项（`A-D11`、`A-D14`）。`agy` 声明支持 `_meta.antigravity.systemPrompt.append` 且注入了 `coda-browser` 时，`session/new` / `session/load` 附带一段静态提示，仅在可以沿用当前会话模型时委派浏览器子代理，并禁止递归。
    - 会话列表：只在用户真实发出首条消息后写入索引；`listSessions` 聚合本中枢登记过的与同工程 `cwd` 下外部 `agy` 建的会话（排除隐藏名单），支持 `limit`（左栏首屏 10 条）与 `hasMore`；探测可读历史先用本地 `transcript.jsonl` 快检（避免为列表拉起 worker），未命中再回退按 `updatedAt` 缓存的只读 `session/load`（`mcpServers: []`）+ `session/close`，只返回有可读历史或仍在运行 / 后台运行的会话。
    - `dsh` 专属：按进程记模型路由插件状态，随会话详情与 `acp.session.updated` 带 `router`；把插件上报的权限预设表合成为「权限」模式项（切换由插件执行，失败 `502 ACP_CONFIG_FAILED` 带插件原因；只传递用户显式选择的预设）；新建 / 续接后等插件就绪再对齐一次（使用内核报告的原生选项）；发提示词前通知模型桥重算目录；回合中追加、带图片的消息与斜线命令经插件送达，插件没连上时回合中再发返回 `409 ACP_TURN_RUNNING`；插件转述的实时分片（只认该会话所在进程的登记号）经 `live.rs` 对账后以 `acp.live.delta` / `acp.live.commit` / `acp.live.drop` 推给页面，定稿的思考与正文先与实时尾巴核对再决定是否下发。
- `src/codex/`（本机官方 Codex CLI 内核中枢，`codex app-server --stdio`，经 `KernelHub::Codex` 接入同一组 `/api/harness/acp/*?vendor=codex` 严格本机路由，零接触 `~/.codex/` 凭据，不直接改写用户 `config.toml`）：
  - 会话标题由 `mapper.rs` 提取，`hub.rs` 和 `hub/actions.rs` 同步给订阅端。`hub.rs` 处理会话中的权限切换和新草稿的权限选择，`hub/agents.rs` 区分可单独配置与由 Codex 管理的子代理。线程和回合通过 `mapper.rs` 的 `applyApprovalPolicy` 指定审批策略和审批人，详见[会话恢复与性能](../../docs/harnessCodexDesign.md#22-会话恢复与性能)。
  - `hub/actions.rs` 分派内核操作；插件、插件市场、钩子、技能开关与 MCP 登录由主人逐项点按钮，由 CLI 写自己的配置。`hub/items.rs` 投影回合里的正文、思考、计划、工具、提示与失败原因。`hub/agents.rs` 把子代理与后台命令归到启动它的会话，整理成任务清单。原生配置、计划模式与技能输入、子代理和审查等条目的映射范围见[本机 Codex 功能覆盖](../../docs/harnessCodexDesign.md#23-本机-codex-功能覆盖)。
  - `host.rs`：面向 `coda-runtime` 本机模型桥的宿主接口 `CodexModelHost`（登记 `register` → `CodexBridgeTicket`、吊销 `revoke`、查询实时 Coda 账号与自定义模型目录 `catalog`、接收模型桥的重试通知 `onRetry`），另有代搜结果随搜索条目保存的格式 `SearchNote`；本 crate 不反向依赖 `coda-runtime`。
  - `catalog.rs`：给 Coda 通道生成 Codex 模型目录（`model_catalog_json`），以 CLI 自带目录为模板填入窗口、思考强度与能否看图；先让 CLI 自己读一遍，不接受时不带它启动。
  - `binary.rs`：宽松探测本机 `codex`（设置路径优先，否则查 `PATH` 及常见全局目录；Windows 自动解析 npm `.cmd` 垫片至 `node.exe` + `codex.js` 直接启动，不经 `cmd.exe`；校验 `--version` 与 `app-server --help`，不做严苛版本封锁）；构造原生通道（`app-server --stdio -c analytics.enabled=false`）与 Coda 模型桥通道（`-c model_provider="coda"`、`model_providers.coda.*`，运行令牌只经环境变量 `CODA_CODEX_BRIDGE_TOKEN` 传入并经 `shell_environment_policy.set` 在子 shell 里置空，不覆盖用户自己的 `exclude`）的 `LaunchSpec`。两个通道在子进程内关闭原生 Browser Use，电脑操作沿用 CLI 配置，网页走已授权的 `coda-browser`。
  - `mapper.rs`：工具调用沿用 ACP 轨迹分类并合并同一调用的开始和结束时间，回放只读取原始时间戳、缺失时不推算耗时；按明确的工具审批标识识别 Bot 回合里的内部 MCP 授权；映射 `VendorFeatures`、登录方式（ChatGPT OAuth 与 Device Code）、`model/list` 与三区模型选项（`coda` / `coda-custom` / `codex`，含 `"off"`→`"none"` 思考档位兼容与权限预设 `read-only` / `workspace-write` / `workspace-auto` / `danger-full-access`）、`ThreadItem` 与 `replayTurns`（含 `fileChange` unified diff 拆行，`capToolOutput` 把超过 256 KiB 的工具输出省略成开头加结尾）、审批卡（命令/文件改动/权限请求，污点会话剥离 `allow_always`）、`item/tool/requestUserInput` 表单提问与答复映射、`turn/plan/updated`、`thread/tokenUsage/updated`、`skills/list`、`account/read`、`account/rateLimits/read` → `AccountQuota` 与单线程 `config.mcp_servers` 注入格式。内部预设 `step-read-only` 给工作流的只读步骤用，不进权限菜单。
  - `hub.rs`：`CodexHub` 本体。按工程目录维护 `Lane::Native`（用户原配置）与按需拉起的 `Lane::Coda` 双通道进程池（`connEpoch` + `connectLock` 防停服/切路径竞态，复用 `AcpConnection` 与 `coda_core::supervisor::processGroup`）；新建会话创建延迟草稿 `draft-<uuid>`，允许首条发送前自由切换 Coda / Codex 模型且不产生空线程文件；首条发送按模型路由执行 `thread/start` 并绑定 `threadToSession`，断连后继续发送自动重签工具包并 `thread/resume`，支持 `turn/steer`、`turn/interrupt`、`thread/fork`（不继承 `danger-full-access`）、`thread/list` 跨 provider 合并当前工程的内存摘要、`thread/read` 确认工程和通道后用 `thread/resume` 回放（写入权被占用时只读回放，见[本机 Codex 设计](../../docs/harnessCodexDesign.md)）与 `serverRequest/resolved` 撤卡；登录/退出与 `models/refresh` 同步广播 `acp.status` 与会话配置更新；同一会话的加载、重连准备和关闭共用 `acp/hub.rs` 的 `SessionLoadLocks`，探测缓存与回放规则见[内核接入设计](../../docs/harnessAcpDesign.md)；仅持久化非机密 `<data>/harness/codexSettings.json` 与 `codexHiddenSessions.json`。工作流的只读步骤载入线程前先读 Codex 的设置，停用主人自己接的 MCP、插件和应用，读不到设置就不开始：Codex 对自称只读的 MCP 工具不发请求就直接执行，中枢拦不住。
- `src/kernels/`（本机内核管理的本地部分，设计 `docs/harnessKernelManagerDesign.md`）：`mod.rs` 判断安装来源、定位 npm、规定 Coda 自装目录与 Node.js 摘要；`plugins.rs` 只读各 profile 与已装插件的 `package.json`，推导导入参数。替换程序前用 `acp/process.rs` 的 `holdKernel` 核对当前应用是否在用，并占住程序直到替换完成。
- `src/quota.rs`：外部账号额度统一数据模型（`AccountQuota`、`QuotaGroup`、`QuotaBucket`，仅驻留内存不落盘）与解析器：`parseAgyUsageJson` / `classifyAgyUsageError`（解析官方 `agy usage --json`）、`parseClaudeAuthStatus`（仅提取 `claude auth status --json` 的非隐私登录态与订阅档位，显式丢弃邮箱与组织字段）、`inspectClaudeUsageScreen` / `parseClaudeUsageScreen`（共用当前 [Claude Code 额度面板](../../docs/harnessTermViewDesign.md#61-顶栏内核切换条tv-d10) 的正文范围，按条切分并合并折行，取名称、百分比、重置时间与限流提示，提供脱敏原文兜底）。

## 进展与待验收

- `agy` 与 `dsh`（DS1–DS3）已合入，`dsh` 在 Linux 与 macOS 测试客户端上用真实模型跑过，Windows 与安装版验收待做。
- 本机 `codex` 已在 macOS arm64 用隔离目录做过端到端验证。Windows 验过启动、握手、草稿、会话列表、跨工程拒绝、并发回放、分叉与离线中断，模型桥端到端待做。Linux 用脚本模型、macOS 测试客户端用真实模型跑过功能与桌面界面，安装版验收待做。
- Harness 与 Science 共用内核（`SessionScope`）待实机验收，见[分期](../../docs/externalKernelDesign.md#10-分期与验收)。

## 常用命令

```sh
CARGO_NET_OFFLINE=true cargo check --locked -p coda-local-kernel
CARGO_NET_OFFLINE=true cargo clippy --no-deps --locked -p coda-local-kernel -- -D warnings
```
