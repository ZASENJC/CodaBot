# Harness 远程与外部内核

[返回仓库总纲](../../AGENTS.md) · 本页是总纲的强制细则，路径以仓库根为准。本页只写约束，实现、界面与文件布局见各节列出的设计文档。

## 远程 VPS

代码在 `crates/codaHarness/src/remote/` 与 `packages/harness/src/remote/`，设计见[远程设计](../harnessRemoteDesign.md)。

### 访问与连接

- `/api/harness/remote/*` 全部路由（含 GET 与事件流）过 `routes/guard.rs` 的 `strictLocal`，接力与配对设备一律 `403`，不进对外 `/mcp`。
- 连接层显式拒绝服务端发起的转发、agent 与 X11 通道，不实现 `-A` / `-R`。
- 服务器指纹变更硬阻断。

### 远程工具组 `harnessRemote`

`vps*` 工具覆盖远端终端操控、文件、端口、Git 审阅与镜像同步，设计见[工具包设计](../harnessRemoteToolkitDesign.md)。

- 对本机主人的 Coda 与 Work 对话回合展开。全局 MCP 令牌的会话看不到，对外只经作用域授权开放：
  - Harness 里的本机内核会话由 Coda 随会话自动授权。
  - 其他 MCP 客户端由主人在 Harness 远程面板「⋯ → 外部 Agent 授权」按客户端签发 `coda_hrt_` 令牌，限定工具子集、主机范围与本机工程目录，可吊销。
- 以上两类外部来源另受这些约束：
  - 需要主人授权的调用只在 Coda Harness 页面弹卡，外部客户端自己的确认不算数。
  - 接管随 MCP / ACP 会话结束交还。
  - 发往远端的文字做密钥特征扫描，本机路径限授权目录。
- 主机与凭据编辑、信任指纹、批准信任门待审、tmux 与远端助手同意、结束远端会话、删除绑定、OSC 52、清理痕迹只给真人，不做成工具。
- 开新终端、申请接管、借用主人正在控制的终端、代答远端权限类对话框一律弹主人授权卡，自动与完全放行模式也不免。
- 真人在接管期间按任意键立即收回，且该键不发往远端。
- 读过远端终端或命令输出的回合启用污点护栏（本机高风险操作逐次确认，完全访问模式除外）与本机内容外传闸门。
- `vpsSyncHandoff` 的 `to=remote` 每次弹主人卡并列出要推送的提交，`to=local` 切换分支或改用远端历史时同样弹卡。
- `vpsWorktreeOpen`（新建工作树工程）每次弹主人卡。

### 工作树镜像的信任门

镜像目录内有主人尚未确认的远端可执行配置或 Agent 指令文件改动时：

- Harness 与 Science 的本机内核会话（含手机接力与联调来信）一律由宿主在发送前拒绝，审阅后才能发。
- Coda 内核回合在本机 `bash` 运行前必弹 diff 卡，不受权限模式与「本轮都允许」豁免。拒绝或无提问通道即拒绝执行，模型不得绕过。
- 根目录 `AGENTS.md` 待审时，Coda 内核回合不载入它。
- 「变更」页的提交会运行仓库钩子，同样拒绝（不弹卡，回同步面板审阅）。

### 可选远端助手

- 只在主人按主机明确同意后才下载、上传与运行，缺省不使用。
- 仅经 SSH `exec` 通道 stdio 运行，随会话退出，不常驻、不开端口。
- 每次上传与启动前核对签名包的 SHA-256。

### 远程联调

设计见[远程联调](../harnessRemoteLinkDesign.md)。

- 默认关闭，由主人按同步绑定开启。通道由本机经助手发起，助手只在远端 `run/` 下监听本账号可连的 Unix 套接字，不实现 `-R`。
- 远端只能读写该绑定的本机工作区，`.git/`、硬排除与密钥类文件除外，信任门清单不可写。
- 本机命令默认逐条弹主人卡，主人不在即拒绝。主人可按绑定改为以下两种：
  - 「智能允许」：规则先判，其余交给主人选定的判断模型，模型出错或超时一律弹卡。
  - 「完全访问」：有时限，到期降级。
- 硬性禁止在任何模式下都拒绝。删除目标不确定、待审项与隐藏字符在完全访问以外的模式必弹卡（`L-D13`）。
- 来信只投给主人选定的本机内核会话，会话、原文与权限由宿主决定。以下几条保持到来信引出的后台任务停下：
  - 一律逐项确认，不沿用完全访问和「本会话允许」，主人写进 Codex 自己配置的长期允许除外。
  - 会话按读过不可信内容处理。
  - 远程工具只能操作来信所在主机。
  - 回复与经工具包发出的内容过外传闸门。
- 来信可自动投递给 Codex 与 `dsh`，`agy` 须主人逐条点击。
- 联调状态只在内存，断线、停止、绑定删除或退出即失效。

## ACP 和本地内核

代码在 `crates/codaLocalKernel/`、`packages/harness/src/acp/` 与 `packages/science/src/workspace/centerStage/`，Harness 与 Science 单聊共用。设计见[外部内核](../externalKernelDesign.md)、[ACP](../harnessAcpDesign.md)、[dsh](../harnessDshDesign.md) 与 [Codex](../harnessCodexDesign.md)。

### 访问范围

- 原始 ACP 路由 `/api/harness/acp/*`（含 GET 与事件流）全部列入 `relayLocalOnly` 与 `pairedLocalOnly` 并过 `guard::strictLocal`，不进对外 `/mcp`，仅限桌面端 Harness 与 Science 的页面使用。
- 可信设备仅经[可信接力](#可信接力)的接口访问。Bot 仅复用 Rust 适配，独立授权见 [Bot 单聊](./bot.md#单聊本地内核)。
- 三个内核的会话、设置与持久化文件互不相通。两个产品共用同一内核的中枢、设置与登录状态，会话按产品分开，互不可见。

### 可信接力

- 仅经 `/api/harness/relay/*` 允许已核验同账号的原生设备申请，逐台授权。与 [Bot 设备](./bot.md#主工作机与对话同步)分开批准和撤销。
- 电脑本机核对校验码，可随时收回或撤销。
- 只有持有获批设备私钥且控制当前会话的用户才能输入和处理单次授权。
- 持有获批设备并控制该会话的手机还可以做下面几件事（[接力直达](../harnessRelayDirectDesign.md) `HD-D11`、`HD-D13`）：
  - 切换这个会话的权限模式、终端沙盒和完全访问，不含 Bot 与 Work 共用的 Coda 权限模式。
  - 暂存、提交与切换工程的 Git 分支。
  - 处理含「始终允许」在内的授权选项。
  - 使用电脑自定义供应商的模型。
  - 发起内核登录，需要浏览器的步骤在电脑完成。
- 主机档案、SSH 凭据和首次指纹确认留在电脑，凭据不离开电脑。
- 外部会话的归档表存在电脑设置里两端共用，只经专用路由与接力 `archive` 动作写入。
- Science 单聊复用这份批准。打开内核、改选项、发送与作答由获批设备逐次签名，撤销设备、关闭接力或切换账号即停止进行中的回合，完全访问只能在电脑上开启。
- 原始 ACP、VPS、MCP 接口不放宽，未经账号验证的配对设备不可用。

### 三个内核共同遵守

- 都用自身原生工具，Coda 只注入随会话授权、令牌只在内存的工具包，不桥接其他内部工具。例外是联网搜索：`dsh` 与使用 Coda 模型的 Codex 按主人选的搜索服务代搜，联调来信引出的搜索逐次由主人确认。
- Harness 会话按开关注入四种工具包：远程（`A-D11`）、协作空间（[工具包设计 §6](../workWorkspaceToolkitDesign.md)）、受控浏览器（`A-D14`）与工程记忆。
- Science 研讨只注入 `coda-science`、`coda-memory` 与 `coda-browser`，绑定当前论文工作区，没有进行中的回合一律拒绝，每次调用都经 `reviewToolCall()`。
- `coda-science`（当前论文工作区的科研工具）与 `coda-memory`（当前工程或论文工作区的记忆）和 Coda 对话共用同一份实现，只认该会话的令牌。Harness 会话的工程记忆按记忆库规则执行。
- 会话经这些工具包读过远端或网页内容、或收过联调来信即带污点：授权卡去掉「总是允许」，改写工程记忆须主人在授权卡上确认。内核自带的网页工具不在此列。
- `initialize.clientInfo` 如实申报产品名（`Coda Harness`，独立 Science App 为 `Coda for Science`），严禁伪装白名单 IDE。
- 进程由 `coda_core::supervisor::processGroup` 托管（进程组 / Job Object）。

### `agy`

- 只经本机未修改的官方 `agy acp` / `agy usage --json` 公开参数白名单运行。
- 凭据零接触：严禁读取或提取任何 `~/.gemini*` 凭据，认证完全委派 `agy` 官方流程。
- 严禁接入 `modelProxy` / `offlineProviders` 用作模型代理。
- 默认不附 `--dangerously-skip-permissions`，只在主人于权限菜单亲手开启「完全访问」并确认风险后附加（`A-D12`）。
- 工具包只经 ACP 公开字段 `mcpServers` 注入。

### `dsh`

- 只启动用户自行安装或经主人确认由 Coda 安装的程序，须未修改且在支持版本表内。
- 会话参数只有 `--version`、`--profile acp`、`--patch <覆盖层>`。进程只追加 `DSH_TELEMETRY_DISABLED=1`、补全 `PATH`，主人没有自选搜索来源时另设 `DSH_WEB_SEARCH_PROVIDER=coda`。
- 严禁读取 `DSH_HOME` 下的凭据、`.env` 与档位配置，不直接写用户配置。只读两类文件：`sessions/` 下的会话日志用于展示，各 profile 与已装插件的 `package.json` 用于插件管理。
- 模型路由插件只在本次启动经覆盖层加载。覆盖层只含一次性引导令牌，就绪即删。
- 完全访问是 `dsh` 自己的权限预设，须主人亲手选择并确认，Coda 不代答授权。

### `codex`

- 经官方内置 `codex app-server --stdio` 运行，按宽松版本策略探测。
- 零接触 `~/.codex/` 凭据，不直接改写用户 `config.toml`。插件、钩子、技能开关与 MCP 登录由主人在电脑上逐次操作后交 Codex 自己写入。
- 按工程维护原生与 Coda 模型桥两个通道的进程。模型桥运行令牌只经进程环境变量 `CODA_CODEX_BRIDGE_TOKEN` 传入，并由 `shell_environment_policy.set` 在子 shell 里置空。
- 工具包经该会话线程的 `config.mcp_servers` 注入。
- 完全访问预设（`danger-full-access`）不持久化。默认只作用于当前会话。主人在电脑上确认沿用后，本次运行中在电脑上为同一工程新建的 Harness 对话也使用完全访问。在电脑上切回普通权限后停止沿用。打开历史、分叉、手机接力新建和其他产品不继承这项选择。

### 本机内核管理

代码在 `crates/codaLocalKernel/src/kernels/` 与 `crates/codaRuntime/src/routes/harnessKernels/`，设计见[内核管理](../harnessKernelManagerDesign.md)。

- 安装、更新、切换与插件变更都由主人在本机桌面窗口逐次点击确认，不自动更新、不提权、不修改内核程序、不碰凭据。
- `/api/harness/kernels*` 列入 `relayLocalOnly` 与 `pairedLocalOnly` 并过 `guard::strictLocal`，不经接力、模型工具或对外 `/mcp` 开放。
- 页面只能传内核、动作、支持表内的版本与插件名，程序、参数和下载地址由后端决定。
- 来源只有官方安装脚本、npm 官方源（可选 npmmirror）、Homebrew 与固定 SHA-256 的 Node.js。
- 已有程序按原安装方式更新，判断不出来源或目录不可写时不动。
- 有回合在运行时不替换原位置的程序。替换期间占住程序、不启动新进程，退出应用时等替换完成。
- 插件只经 `dsh plugin --profile acp` 增删，不提供不兼容插件的强制放行。
- 插件安装脚本默认拦下，主人单独确认后只放行该次报告的包。`pnpm` 会记住，确认框须写明以后不再询问。
- 日志去掉令牌与地址里的账号。

## SSH 凭据与同步

- 私钥正文、密码与口令只存系统钥匙串作用域 `harnessSsh`（`coda_core::credentials::Vault::harnessSsh`），磁盘只留不透明句柄与服务器指纹。钥匙串不可用时直接报错，不降级为明文。
- 主机档案、同步元数据、冲突版本与本机回收目录都在 `<data>/harness/`，均在项目目录之外，不同步 `.git`。各文件位置见[远程设计 §3.1](../harnessRemoteDesign.md#31-全局数据目录凭据与认证)。
- 对外 MCP 授权只存令牌摘要。
- 跨 App 同步绑定锁在用户级共享状态目录的 `coda-shared/syncBindingLocks/`，不在任何产品数据目录或项目目录内。
- `~/.ssh/config` 与 `~/.ssh/known_hosts` 只读参考，绝不写入。
- 远端写入范围仅限下面三处，不读取或修改用户的 `~/.tmux.conf` 与其他远端文件：
  - `${XDG_CACHE_HOME:-~/.cache}/coda-harness/`，含上传、同步暂存区、远端回收目录与助手目录。
  - 受管 tmux socket（`tmux -L coda-harness -f /dev/null`）。
  - 主人授权的推送，写进同步仓库的 `coda-local/*`，能快进时更新其工作区。
