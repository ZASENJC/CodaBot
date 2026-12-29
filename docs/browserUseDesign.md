# 受控浏览器（Browser Use）安全与能力加固设计

> 状态：B1、B2、B4（`B-D12`）与浏览器任务委派（`B-D13`）均已合入 `dev` 并默认开启，B3 按 §8 第 8 项推迟。已验证：Windows x64 桌面编译与实机（Edge 与 Chrome 均验证 `--remote-debugging-pipe` 零监听调试端口、Job 进程树回收、本机过滤代理、回环始终阻断、页内 `fetch` / WebSocket / Worker 回环阻断、`SENSITIVE_INPUT` 含跨源 OOPIF、`CONTROL_RECLAIMED` 与交还 `STALE_REF`、内嵌策略核验），合入后的修复（网址外传闸门子串比对、Linux GNOME / KDE 系统代理检测与超时退让、按浏览器主进程退出结束会话）过了 Linux x64 `coda-runtime` 编译检查。**待验收**：macOS 编译检查，macOS 与 Linux 管道与过滤代理实机核实，桌面与接力 UI 交互实测，§5 的 B4 关键验收，以及 `B-D13` `action: "task"` 子循环的实机验证。B4 经现有账号接力即可跨网使用，不依赖 WebRTC 与 TURN，状态同步为按需轮询。
> 权威边界：全仓通用红线与立项分支流程服从 [`AGENTS.md`](../AGENTS.md)，客户端单 Rust 宿主与原生内置工具服从 [`docs/developerWhitepaper.md`](./developerWhitepaper.md) 与 [`docs/nativeToolsAndRustBuildDesign.md`](./nativeToolsAndRustBuildDesign.md)，回合污点与外传闸门的现行实现沿用 [`docs/harnessRemoteDesign.md`](./harnessRemoteDesign.md) §8.2、§9，人机控制权语义沿用其 §5.5（`H-D18`），前端视觉服从 [`docs/designSystem.md`](./designSystem.md)。外部同类产品只作参考，本文只写本仓库自己的设计决策。

---

## 1. 背景与改造前基线

内置工具 `browser` 由 `crates/codaRuntime/src/builtinTools/browser.rs` 声明、`crates/codaRuntime/src/executors/browser/` 原生实现。以下基础特性沿用至今，本立项不改：

- **启动与会话**：探测本机 Edge / Chrome / Chromium，`--headless=new`，每个会话一个临时 profile、不带主人的登录态，经 `process::Owned`（进程组 / Job Object）托管；每个 `ownerSession` 独占一个浏览器进程，最多 8 个，没有闲置超时，满额时回收最久未用且空闲的会话，进程树回收后再删 profile。
- **感知与脚本**：以无障碍树（`Accessibility.getFullAXTree`）分页快照，元素用 `ref` 引用，快照变化后旧 `ref` 失效（`STALE_REF`）；不向模型开放任意脚本，`Runtime.evaluate` / `callFunctionOn` 只用于宿主自带的读取、定位与填写片段。
- **动作与结果**：`open`、`navigate`、`snapshot`、`read`、`click`、`hover`、`type`、`pressKey`、`scroll`、`screenshot`、`tabs`、`newTab`、`selectTab`、`closeTab`、`close`（另有 `B-D13` 的 `task`），逐动作白名单校验参数；每个结果都带当前页的 `url` 与 `title`（网页可控文字）。
- **网址策略**：主导航只允许 `http(s)` 与 `about:blank`；`Fetch` 拦截每个请求（含重定向与子请求），Worker 等非页面目标自动附加后同样拦截，页面绕过 Service Worker；私网、回环、保留地址与字面 Fake-IP 拦截，域名经 DNS 预检（10 s 缓存）；配置可开 `allowPrivateNetwork`（回环仍拦，§8 第 6 项）。
- **准入**：受限上下文与 iOS 本机宿主拒绝工具调用；画面与人工输入路由拒绝本机配对设备（`RequestSource::Paired`），同账号接力按本机主人放行。对外 MCP 与 v2 插件桥见 §3.5。
- **反检测**：`--disable-blink-features=AutomationControlled`，并以从 `chrome://version/` 读到的客户端信息覆盖 UA（只去掉 `HeadlessChrome` 标记）。

改造前（B1、B2 之前）的缺口：`browser` 不是回合污点来源、不过外传闸门，自动模式下免授权（理由是临时 profile 不带登录态，但主人可经 `/api/browser/input` 在画面里登录）；CDP 经 `--remote-debugging-port=0` 的回环 WebSocket 端口连接；DNS 预检与实际连接之间有重绑定窗口，WebSocket 与独立 Worker 不一定经过请求拦截，浏览器沿用系统代理、解析发生在代理侧；人工输入与 Agent 动作只经同一把 `actions` 锁串行，没有控制权状态；下载一律拒绝、没有上传。§2 按严重度列出由此产生的问题。

## 2. 问题

按严重度排序：

1. **网页内容可直接注入、且无护栏**：自动模式下 `browser` 免授权，读到的页面文字（含每个结果都带的标题）进入模型上下文后，回合不带污点；随后的本机高风险操作（`bash`、写文件）只走普通审查。这与远端终端已有的污点护栏不对称。
2. **本机内容可经浏览器外传**：模型读过本机文件后，可以把内容 `type` 进网页表单或拼进 `navigate` 的网址，外传闸门不覆盖。
3. **人机控制权不清**：人在画面里操作时，Agent 仍可在下一个锁窗口插入动作；人操作后 Agent 手里的 `ref` 可能已对应别的元素；主人在画面里登录后，Agent 自动模式免授权的前提（不带登录态）不再成立，但没有任何提示。
4. **本机其他进程可接管调试端口**：回环 WebSocket 端口在浏览器存活期间对本机任何进程（含其他系统用户）可连，可读写页面与 cookie。
5. **DNS 重绑定与绕过请求拦截**：见 §1 末段。
6. **能力缺口**：无受控上传；无受控下载。遇到登录、支付、验证码页面时交还主人的流程由 §3 `B-D6`、`B-D7` 解决。

## 3. 关键决策

### 3.1 护栏（B1）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `B-D1` | 网页内容即污点 | `browser` 整体并入 `taintSources`：每个动作的结果都带网页可控的标题与地址，按动作拆分没有收益。污点回合内本机高风险操作沿用 `reviewTaintedTurn` 逐次确认，`taintedReason` 改为同时说明远端终端与网页内容。同时把 `browser` 除 `upload` 外的动作列入 `isTaintSafe`（§8 第 1 项），其出网内容由 `B-D3` 闸门兜底；`B-D1` 与 `B-D3` 必须同一阶段落地，否则读过网页后的每个浏览器动作都会弹卡 |
| `B-D3` | 外传闸门覆盖浏览器 | `type` 的文本与 `navigate` / `open` / `newTab` 的网址在执行前经 `TurnGuard::localContentHits` 比对本回合本机内容指纹；命中则弹主人授权卡（自动与完全访问模式也不免），只显示来源标签不显示内容。精度分两档（§8 第 3 项）：`type` 文本用现行整行与片段指纹，与 `vpsTerminalSend` 同一套；网址先做百分号解码（`+` 视为空格）再只用高精度凭据子集比对，避免 UUID、Git SHA 等常见网址片段误报；每个网址片段除整段比对外，原文与各解码结果的每一行还从行首及任一非字母数字字符之后按已登记凭据的长度截取子串比对（先以前缀滚动哈希查预筛位图、命中再精确比对，开销与「起点数 × 长度种类数」成正比），凭据被拼上前后缀、放进子域名、路径或文件名（如 `x_<凭据>`、`~<凭据>`、`<凭据>.png`、`<凭据>.example.com`）时同样命中；规范化后与原文不同的路径另行扫描。授权卡复用 `harnessRemoteCards::exfilCard`，抽到 `builtinTools` 公共位置由两处共用 |
| `B-D6` | 敏感输入交还主人 | 目标元素为密码框或支付卡号、验证码类输入（按 `type=password` 与 `autocomplete` 的 `current-password`、`new-password`、`one-time-code`、`cc-*` 判定，不按网址关键词猜测）时，`type` 一律拒绝并返回 `SENSITIVE_INPUT`，提示主人在画面里亲自输入。`pressKey` 发往当前聚焦元素前做同一判定，防止逐键代填。验证码页面同样交还主人，不做识别或绕过 |
| `B-D7` | 人机控制权 | 与 `H-D18` 及 `plan/remoteDesktop` `RD-D14`「人类输入即刻抢占」一致：会话增加 `control: agent \| human`，缺省 `agent`（与终端缺省「我控制」不同，理由是临时 profile 与自动模式免授权，见 §6）。① 主人在画面里任一人工输入（点击、按键、滚动，不含悬停移动与画面订阅）即切到 `human`；触发切换的那一下是否送达页面见 §8 第 7 项。② 切换时正在执行的 Agent 动作结束后返回 `CONTROL_RECLAIMED`，之后的 `click`、`hover`、`type`、`pressKey`、`scroll`、`navigate`、`newTab`、`selectTab`、`closeTab`、`upload` 均返回 `CONTROL_RECLAIMED`；`snapshot`、`read`、`screenshot`、`tabs` 仍可用。③ 只有主人点「交还」才回到 `agent`，Agent 不能自行恢复；交还时清空全部 `ref`，Agent 必须重新 `snapshot`。④ 交还提示写明：若主人在此会话中登录过，Agent 将以该身份继续操作，会话关闭即随临时 profile 删除；交还本身即主人对此的授权。⑤ 接管与交还经 `/api/browser/*` 现有准入：配对设备拒绝，同账号接力按本机主人放行 |

### 3.2 连接面（B2）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `B-D4` | CDP 改走管道 | 用 `--remote-debugging-pipe` 取代 `--remote-debugging-port=0`，不再开放调试端口，`cdp.rs` 改为在管道上收发以 NUL 分隔的 JSON。POSIX 经子进程 fd 3/4 传入；Windows 下 `std::process::Command` 不能按 CRT 文件描述符继承句柄，需在保持 `process::Owned` Job 托管的前提下另行实现（§8 第 4 项），未经三平台实机核实前不写成已通过 |
| `B-D5` | 出网经本机过滤代理 | 浏览器以 `--proxy-server` 指向宿主进程内的回环过滤代理，只实现 HTTP 转发与 `CONNECT` 隧道，不解密 TLS；代理自行解析并按「实际连接的 IP」判定私网，消除重绑定窗口，覆盖 WebSocket 与 Worker。须同时：以 `--proxy-bypass-list=<-loopback>` 取消 Chromium 对回环地址的隐式直连，以 `--disable-quic` 强制走代理，以 WebRTC 只走代理的 IP 处理策略阻止 UDP 直连局域网（各标志实现时实机核实）。`Fetch` 拦截保留做导航层的可读报错。系统代理与 PAC 环境的处理见 §8 第 5 项；代理端口只放行公网目标 |

### 3.3 上传与下载（B3，已推迟，见 §8 第 8 项）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `B-D8` | 受控上传 | 新增 `upload` 动作：按快照 `ref` 指向 `input[type=file]`，文件只能来自当前工作区相对路径（复用文件工具的工作区路径校验）；`packages/bot` 对 `browser` + `action: "upload"` 返回 `requireConfirmation`，判定放在 `autoTools` 与 `full` 提前放行之前，任何模式每次弹主人卡（属「对外发送或上传」）；文件内容同样过 `B-D3` 闸门；不列入污点安全名单 |
| `B-D9` | 受控下载 | 缺省仍拒绝。配置开启后只下载到工作区 `downloads/`，限制单文件大小与总量；`read` 等本机来源工具读取该目录内文件时改记回合污点、不记本机内容指纹，否则下载会成为绕过 `B-D1` 的通道 |

### 3.4 明确不做

- **不开放任意脚本**：继续不提供 `evaluate` 类动作，需要的读取能力以宿主内置片段实现。
- **不做反检测扩张**：保持 §1 现有的标志与 UA 覆盖，不做指纹伪装、验证码绕过或规避站点自动化检测。

### 3.5 对外 MCP、插件桥与 Science 研讨会话

- 新增与修改的动作经同一份注册对外暴露（[一份实现，多处对接](./rules/tools.md#一份实现多处对接)）；`CONTROL_RECLAIMED`、`SENSITIVE_INPUT` 对 MCP 调用同样生效。
- Science 单聊（`/api/science/chat/stream`）由外部内核运行，经论文工具包的 `coda-browser` 使用同一 `browser` 工具（动作与任务参数复用内置工具，见[外部内核设计](./externalKernelDesign.md#62-工具)）。只在电脑上的主人回合进行中、原生浏览器桥已装配且内置 `browser` 未停用或卸载时能用；执行与 Coda 回合同走 `builtinTools::browser::callBrowser`（参数校验、`B-D3` 闸门、执行器与结果规范化只有一份），闸门主人卡走该会话的内联授权卡通道，没有通道即拒绝。每次结果经 `ApprovedCall::finish` 记账，`B-D1` 污点与 `B-D3` 指纹在该回合生效。浏览器归属为「论文工作区 + `science:<sessionId>`」，与 Coda 会话一样跨回合保留，动作执行中停止或页面断开即关闭该会话，不在回合结束时关闭；Science 页没有内嵌画面方块，经「设置 → 浏览器会话」（`B-D12`）查看、接管与关闭。手机、接力与配对设备发起的回合不开放。
- MCP 每次调用新建 `TurnApproval`，调用之间没有污点与指纹，`B-D1`、`B-D3` 在 MCP 下不起作用：外部 Agent 自己持有上下文，这一侧只由 `reviewToolCall()` 的权限模式与 Bearer 鉴权约束，不写成已受护栏保护。`upload` 在 MCP 下没有提问通道，直接拒绝。
- v2 插件经 `BrowserBridge` 调用浏览器时，结果记在插件工具名下，`B-D1` 按名登记覆盖不到。本立项不扩到插件，列为已知限制，与 §8 第 2 项一并由维护者决定。

### 3.6 常驻远程状态与接管面板（B4）

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `B-D12` | 跨模式会话面板、标签页接管、Harness 侧边栏、ACP 注入与远程关闭 | ① 宿主新增 `GET /api/browser/sessions`（按启动时间列出运行中的受控浏览器、脱敏来源、当前状态、待输入标记 `attention` 与实时标签页列表 `tabs`；仅允许本机主人与同账号接力，未初始化桥接器时直接返回空列表不拉起浏览器）与 `POST /api/browser/close`（主人确认后立即关闭浏览器进程树并释放槽位）。② `/api/browser/{stream,input,handback,close}` 在保留既有 `directory` / `toolSessionId` 作用域校验的基础上，允许已核验的本机主人与同账号接力（`localOwner && !restricted`）省略作用域仅凭 `sessionId` 从会话面板接入；本地配对受限设备（`RequestSource::Paired`）与非主人来源一律 `403`，非桌面目标保持 `404`。③ 会话状态增加 `attention: "sensitiveInput"`（模型 `type`/`pressKey` 命中 `SENSITIVE_INPUT` 时置位；人工按键/输入、导航、标签页切换、交还或关闭时清除，只读动作不清除）与 `tabs`（经 `#[serde(skip)]` 不污染模型 `toolResult` 上下文，仅向人工视图接口与 NDJSON `state` 帧输出）；`POST /api/browser/input` 扩充 `selectTab`、`newTab`、`closeTab` 标签页动作（均按工具栏抢占语义切至 `human`）。④ `browserStatusDock.vue` 与 `browserState.ts` 按需轮询会话列表。桌面和同账号接力通过「设置 → 浏览器会话」手动打开面板，优先选择需要敏感输入的会话。展开才订阅画面，收起断流并释放按键。⑤ 会话内嵌固定横屏画面方块与 Harness 侧边栏联动：`messageList.vue`（`codacli`）与 `messageRows.vue`（Harness 的本机内核会话，兼容 `agy` 的 `call_mcp_tool` 懒加载 MCP 调用 `coda-browser` 解包）均将重做后的 `browserPanel.vue` 原位嵌入助手消息流内部——采用圆角卡片外壳 + 左上状态点浏览器图标 + 双行实时动作/页面标题与「正在使用应用内浏览器」副标题 + `min(100%, 520px)` 固定 `16:10` 横屏网页视口（按实际画面等比显示，无遮挡角标、结束保留末帧，纯自有 UI 原语无 Element Plus 依赖）；桌面端外部 ACP 会话通过 `browserToolkit`（`coda-browser`，`coda_brt_` 随会话签发、关闭即收尾并联动污点权限卡，`harnessAcpDesign.md` `A-D14`）默认复用同一套 `NativeBrowserBridge`；在 Coda Harness 下点击内嵌画面方块会切到右侧检视栏固定的「浏览器」标签页（承载 `browserSidebarPane.vue`，支持多会话、标签页、导航、人机接管/交还、敏感输入提醒与关闭浏览器）；当侧边栏正显示同一会话时，消息卡隐藏网页并暂停独立画面流，保留状态、接管提示与用量，侧栏收起或切到其他会话后恢复原预览 |

Harness 检视栏固定提供「浏览器」。点击时优先显示正在运行的会话。没有运行中的浏览器时，主人可由此通过 `POST /api/browser/open` 打开当前工程的独立空白页。手动会话由主人控制，不能交给模型，复用现有工具开关、网络策略、会话上限与临时资料清理。保存局域网访问设置时，运行中的手动会话同步更新后续请求的授权。打开会话内的画面直接定位原会话，不额外创建手动会话。

侧边栏按工具栏、提示条和页脚之外的可用宽高订阅 `GET /api/browser/stream`，成对传入 `viewportWidth` 与 `viewportHeight`（CSS 像素）。停止拖动 120 毫秒后，宿主在动作间隙调整 Chromium 视口。网页排版与输入坐标使用 CSS 像素，侧栏订阅另带 `pixelRatio`，按屏幕倍率请求 1.5 至 2 倍渲染。宿主将画面长边限制在 4096 像素、面积限制在 4,194,304 像素内，先降倍率，超大屏再等比缩小布局。观看流的 JPEG 质量为 84，页脚显示收到的图像尺寸。模型截图按可见区域的 CSS 尺寸采集，侧栏高清显示不额外放大模型输入。

多个视图共享一个真实页面。最后订阅的侧栏决定视口，离开时回到上一个仍在观看的侧栏尺寸，全部离开后恢复默认 1280 × 800。普通预览不改尺寸。重排会清除旧元素引用、释放按下的鼠标键并丢弃旧坐标，保留正在输入的文字、键盘焦点和控制权。前端在鼠标、触摸与滚轮坐标中携带原帧的 `frameWidth` 和 `frameHeight`，宿主拒绝重排前的过期坐标。仅 `VIEWPORT_CHANGED` 丢弃指针队列并保留文字，导航等引起的 `PAGE_CHANGED` 仍清空全部排队输入。

滚轮与触控滚动按显示帧合并，输入队列仅合并同一标签页、同一视口、同一落点和相同修饰键下的相邻滚动。当指针移动且请求积压时，连续滚动的待发落点只保留首尾两个，不跨过点击和按键。触控位移按实际显示比例换算到网页坐标，滚轮距离使用 CSS 像素，按行或按页的事件分别折算，高清倍率不放大距离。宿主直接在指针处发送滚轮事件，不预先移动鼠标。触发人工接管的第一次操作仍只切换控制权，正反位移抵消时也要送达接管请求，侧栏提示显示在页脚，不改变网页高度。

手动新建、切换或关闭标签页时，画面流可能先于操作响应发来新的 `tabId`。此时查看器清空旧画面和待发输入，释放旧标签页的键鼠，等待已发出的标签页请求结束后再开放导航。切页前请求的迟到响应不会覆盖新状态。收起面板、切换会话或卸载查看器时仍取消在途输入。

### 3.7 会话模型与高层浏览器任务委派

主窗口和模块独立窗口各自承载接管面板。只读观察回执表明主人已接管时，控制器立即返回 `needsHuman`。已有模型回执后再次请求失败，任务卡保留累计用量并显示经过脱敏的失败原因。携带 `tabId` 的 `close` 按关闭标签页展示。

| 编号 | 议题 | 决定 |
| --- | --- | --- |
| `B-D13` | 高层任务沿用会话模型 | `controlModel` 默认 `inherit`。留空和旧设置 `auto` 同样沿用会话模型，不查询轻量模型目录。只有显式填写的模型 ID 会触发单独授权。浏览器控制器拥有独立的上下文，保留父回合的权限审查、外传检查、实时预览和人工接管。 |

Harness 的专用本机内核在新建、恢复和分叉会话时默认注入 `coda-browser`。模型根据任务自行判断何时需要实时页面、截图或交互。内置工具首次 `open` 或 `newTab` 启动浏览器并使用启动页。已有会话的 `newTab` 另开标签，显式传入的会话编号仍按原归属核验。用户可在「+」菜单关闭该内核的 Coda 浏览器工具包，开关作用于之后新建或重新载入的会话。通用 ACP、只读工作流步骤、已停用或卸载的浏览器工具不注入。Bot 单聊沿用回合级模块授权。

Harness 的 `coda-browser` 与 Science 研讨回合的同名服务都接受 `{"action":"task","task":"…"}`，可附 `url`、`browserSessionId` 和 `maxSteps`。宿主复用内置控制器，子循环只向模型提供单步动作。内置工具与 MCP 的任务文本结果用一个 JSON 对象返回 `taskStatus`、动作计数、可用的会话和页面状态，以及 `summary` 或 `error`。页面快照和截图留在子循环内。

- Coda 模型通道按回合开始时的选择和当前工程重新核验授权。回合中改选模型只影响下一回合。`dsh` 仅继承已连接、注册成功且无同名冲突的路由，Claude Code 与 Grok Build 的账号模型还需匹配进程登记时的登录会话。指定执行模型时按设置中的 ID 单独绑定。
- 原生账号没有可继承的 Coda 模型时，Codex 和 Antigravity 仅在权限允许且子代理能继承当前模型时委派一次，其他情况直接使用单步动作。子代理直接执行单步动作。此时直接请求 `task` 会在操作前返回 `MODEL_UNAVAILABLE`，主人也可在网页浏览器设置中指定可用的执行模型。
- Harness 同一授权的调用串行。任务参数和每步动作都经过现有来信审查，网页动作沿用会话污点规则。每步按宿主返回的会话号联动预览。Science 保留研讨回合的外传检查和授权卡，排队结束及每一步操作前都复核工具开关。遇到人工接管或敏感输入，任务以 `needsHuman` 结束，交还后用原会话号继续。

`snapshot` 与 `read` 可传 `tabId` 核对当前页，不匹配时返回 `PAGE_CHANGED`。`snapshot` 首次取页可用 `depth`（0–64）限制树深度，后续按同一份快照分页。`close` 携带 `tabId` 时按 `closeTab` 处理，仅关闭指定页；关闭最后一页会结束会话。

`task` 的 `maxSteps` 限制浏览器动作尝试次数，默认 16，范围 1–30。每次调用 `browser` 都算一次尝试，同轮多项动作逐次计入，包括失败和交还主人。达到上限即停止操作。工具决策轮数也按此值封顶。若最后一个动作成功、计划的观察已完成、同批动作全部成功且回执齐全，允许再请求一次纯文本总结。只有明确确认完成且带有结果时才按 `answered` 返回。收尾失败保留会话、步数和防重复操作提示。截断的批次不回放。结果 `details.stepsAttempted` 记录尝试次数，`stepsExecuted` 只计成功次数。

控制器在任务内复用宿主绑定的会话，不用每轮生成会话 ID。控制器可给网页动作附加内部选项 `observe`，在操作成功后紧接着读取 `snapshot` 或 `read`。两个动作分别审查、计步、更新预览，共用一次模型决策。预算用尽、接管、关闭或操作失败时不追加读取。若操作成功而读取失败，回执提示先核实页面再决定是否重试。外部单步参数保持不变。

每个 `task` 单独创建模型会话和运行标识，续轮复用同一请求对象，传输层仍逐次生成独立请求标识和幂等键。已在执行的浏览器动作仍按原有规则收尾。

子循环保留任务目标、调用与回执的对应关系。内部回执省略会话编号、常规状态和未变化的页面信息，保留快照引用、正文和分页字段。同页刷新首屏快照且条目总数相同时，旧快照中位置和内容都未变化的行可省略，保留变化前的值和最新快照的完整引用。单条工具文本超过 48,000 字符时取摘录并保留分页字段。工具文本按从新到旧的顺序计入软阈值，取模型半窗估算量和 12,000 个 UTF-16 单元中的较小值。超过阈值时将已看过且大于 1,200 个单元的旧长回执缩为 400 字符摘录，新一批回执、最近一页快照和错误提示不参与这次缩减。截图只发送给紧接着的那次模型请求，同一批次优先保留较新的，合计最多 20 MiB。被省略的图片替换为文字提示。实际发送仍须通过模型窗口与请求体预检。

任务结果的 `browserUsage` 只统计控制器模型请求。`requests` 为调用次数，`reported` 为提供用量的回执数。总量按 `input`（新输入）、`output`、`cacheRead`、`cacheWrite` 四项相加。缺失回执时只统计已知值，全部缺失时仅展示已知的请求次数。画面卡汇总该卡内的任务，展开可查看明细。主会话、外部内核自己的子代理和单步动作不计入该数字。每日账本继续由模型传输层逐次记录，任务汇总不会二次入账。

`details.status` 继续表示浏览器会话状态，`details.taskStatus` 单独描述子循环的返回结果。

| taskStatus | 判定与处理 |
| --- | --- |
| `needsHuman` | 敏感输入或主人接管，优先于次数上限，保留接续信息，不标为工具失败。 |
| `stepLimit` | 浏览器动作尝试次数已用尽，目标尚未确认。 |
| `failed` | 未耗尽动作预算，但没有任何浏览器动作成功。 |
| `partial` | 有动作成功，但最后一次工具调用失败或模型未给出结论。 |
| `answered` | 至少一次浏览器动作成功，最后一批调用全部成功且收到非空摘要。该值仅说明控制模型已作答，业务目标仍需依据页面结果判断。 |

`stepLimit`、`failed` 和 `partial` 均标记 `isError: true`，继续前应核实当前页面，避免重复提交。取消、拒绝和模型调用异常沿用宿主错误通道。

## 4. 落点

| 层 | 文件 | 改动 |
| --- | --- | --- |
| 污点与闸门 | `crates/codaRuntime/src/approval/guard.rs`、`approval/mod.rs`、`builtinTools/browser.rs`、`builtinTools/harnessRemoteCards.rs` | `B-D1` 登记 `browser`；`B-D3` 网址解码与高精度子集比对，`exfilCard` 抽到公共位置 |
| 启动与连接 | `executors/browser/launch.rs`、`cdp.rs`、`executors/process.rs` | `B-D4` 管道连接与 Windows 句柄继承 |
| 网络 | `executors/browser/policy.rs`、`executors/browser/proxy.rs` | `B-D5` 过滤代理与启动标志 |
| 动作 | `executors/browser/actions.rs`、`browserProtocol.rs`、`builtinTools/browser.rs`、`builtinTools/browserAgent.rs` | `B-D6` 敏感输入判定（`type` 与 `pressKey`）；`B-D12` 敏感标记维护与人工标签页动作；`B-D13` `controlModel` 配置、`action: "task"` 独立操作子循环；`B-D8` 上传、`B-D9` 下载（如实施） |
| 会话与路由 | `executors/browser/{mod,session}.rs`、`routes/browser.rs` | `B-D7` 控制权状态、人工输入即抢占、交还清 `ref`、交还路由；`B-D12` `GET /api/browser/sessions`、`POST /api/browser/close`、`tabs` / `attention` 同步与主人免作用域接入 |
| 审查与契约 | `packages/bot/src/index.ts`、`packages/contracts/frontendApi.json` | `isTaintSafe` 加入 `browser`（`upload` 除外）、`taintedReason` 改写；`upload` 登记为「对外发送或上传」并在提前放行前判定；重编 `crates/codaPluginHost` 内嵌策略；登记 `/api/browser/{sessions,close}` |
| 前端 | `apps/desktop/ui/src/components/builtinTools/browser/`（`browserPanel.vue`、`browserSidebarPane.vue`、`browserStatusDock.vue`、`browserState.ts`、`browserClient.ts`、`browserTypes.ts`）、`apps/desktop/ui/src/App.vue`、`apps/desktop/ui/src/components/agent/conversation/messageList.vue`、`modules/harness/src/rightInspector/harnessInspectorPanel.vue` | 控制权标识与「交还」按钮、敏感输入提示、触屏交互、会话内嵌小窗、Harness 右侧边栏固定「浏览器」栏（同一会话只在侧栏显示画面）、设置里的多会话多标签接管面板 |
| 文档 | `crates/codaRuntime/readme.md`、`docs/botMode.md`、`docs/docMap.md`、`builtinTools/browser.rs` 内嵌 readme 与提示词 | 同步 |

## 5. 分期

| 阶段 | 范围 | 关键验收 |
| --- | --- | --- |
| **B1：护栏对齐** | `B-D1`、`B-D3`、`B-D6`、`B-D7` | 读过网页的回合里 `bash` 逐次确认，浏览器自身动作不额外弹卡；把本机文件内容 `type` 进网页或拼进网址时弹卡，网址里的普通 UUID 不误报；密码框经 `type` 与 `pressKey` 均拒绝代填；人工输入立即挡住 Agent、Agent 不能自行恢复、交还后旧 `ref` 失效；配对设备不能接管或交还 |
| **B2：连接面收紧** | `B-D4`、`B-D5` | 浏览器存活期间没有 CDP 调试端口；重绑定到回环的域名、`localhost`、WebSocket、Worker 与 WebRTC 均不能连到私网；系统代理环境下按 §8 第 5 项的选择行为正确；三平台启动正常 |
| **B3：上传与下载**（已推迟，有明确需求时再立项） | `B-D8`、`B-D9` | 工作区外路径上传被拒；完全访问模式下 `upload` 仍弹卡；MCP 调用 `upload` 被拒；下载超限被拒；读取下载目录文件后回合带污点 |
| **B4：常驻远程状态与接管面板**（已合入 `dev`，待实机验收） | `B-D12` | 空闲零干扰；浏览器运行时设置里出现「浏览器会话」；命中 `SENSITIVE_INPUT` 时显示「浏览器需你输入」；点开弹窗可按需拉流、查看并切换/新建/关闭标签页、人工接管输入并清除提醒、二次确认交还与一键关闭浏览器进程；收起立即断流不耗尽 HTTP/1.1 连接池；配对设备访问 `/api/browser/{sessions,close}` 一律 403 |

- B1、B2 的护栏属于安全行为，合入 `dev` 即默认开启，与 `harnessRemote` 污点护栏「默认开启」一致；预览开关不能控制 Rust 宿主与 `packages/bot` 的判定，MCP、接力与后台任务也读不到页面的 `localStorage`。新增界面入口（控制权标识与「交还」按钮、下载列表）同样默认显示（不设预览开关）。
- B1 后自动模式下读过网页的回合里，本机高风险操作会多弹授权卡；没有提问通道的后台与例行任务回合里，这些操作直接拒绝。

## 6. 与其他立项的交叉

| 立项 | 交叉点 | 约定 |
| --- | --- | --- |
| `plan/codabotAndCliHardening` | `PR-CB-15` 把**高精度凭据子集**外传闸门扩到 `web_fetch`、`browser`、`mcp_*` 与外发 `bash` | 与 `B-D3` 有重叠但不完全相同：`B-D3` 的网址比对用高精度凭据子集，`type` 文本另用整行与片段指纹。高精度子集只实现一份，已随 B1 落在 `approval/guard.rs`，`PR-CB-15` 实施时直接引用 |
| [`sessionGoalDesign.md`](./sessionGoalDesign.md)（`G-D9`）、[`subagentForkDesign.md`](./subagentForkDesign.md)（`F-D8`） | 污点跨轮与分叉继承 | 浏览器带来的污点作为普通回合污点，同样适用段内续跑与分叉的继承规则，不另设规则。普通相邻回合之间污点不继承，上一回合读过的网页留在历史中而本回合不带污点，与 `vps*` 现状相同，列为已知限制 |
| [`remoteDesktopDesign.md`](./remoteDesktopDesign.md)（`RD-D14`） | 人机控制权 | 共用「人类输入即刻抢占、Agent 不能自行恢复、交还后先复检再操作」的语义（`B-D7`）。差异只在缺省持有者：浏览器缺省 `agent`，远端终端缺省「我控制」，`RD-D14` 的桌面工具逐次授权；差异原因在 `B-D7` 写明 |

## 7. 已知限制

1. `type` 文本被拆成短于指纹最小长度（24 字符）的多段、或经编码改写后发送，闸门比对不出；与 `vpsTerminalSend` 的现有限制相同。网址闸门同样比对不出经编码、改写大小写（如写进主机名后整体转小写）或前面直接粘连字母数字（如 `abc<凭据>`）的凭据；以 `_`、`-` 等非字母数字字符开头的凭据，前面紧贴字母数字时（如 `x_<以下划线开头的凭据>`）同样比对不出。反过来，敏感来源文件中形似高熵词的接口地址片段（如 `.env` 里较长的「主机名/路径」）也会收入高精度子集，访问该地址及其子路径都会弹卡。网址比对耗时随网址长度与本回合登记的凭据数上升，期间持有回合护栏状态锁：实测（release）登记 1 万条凭据时，64 KiB 对抗网址最坏约 30 ms，截断上限 1 MiB 最坏约 0.5 s。
2. 普通相邻回合之间污点与指纹不继承（见 §6）。
3. 对外 MCP 与 v2 插件桥不受 `B-D1`、`B-D3` 保护（见 §3.5）。
4. 主人经接力在画面里输入的密码会经过中继连接；界面在敏感输入提示中注明，建议在电脑本机输入。
5. 系统代理检测只识别标准代理环境变量、Windows WinHTTP 设置与 WPAD、macOS `scutil --proxy`、Linux GNOME（`gsettings`）与 KDE（`kioslaverc`）设置，浏览器策略文件等其他途径配置的代理识别不到；Linux 两种桌面设置都查、不按当前桌面区分。检测总时限 3 秒，超时（如 Windows WPAD 探测过慢）或无法确认时按已配置处理（§8 第 5 项：不让依赖系统代理上网的用户断网），该会话退回 `Fetch` + DNS 预检、失去过滤代理的加固，每次打开会话重新检测。
6. 会话以浏览器主进程退出为结束信号（每 0.5 秒轮询），关闭时进行中的 CDP 调用立即失败。Windows 上并发启动的其他子进程若在句柄继承窗口内拿到管道写端副本，会话仍能按时结束，但管道读线程与事件分发任务要等那个子进程退出才结束。`executablePath` 须指向浏览器主程序本身，启动后自行退出、另起浏览器进程的包装程序会被当作浏览器已退出。
7. 本机运行 TUN 模式代理并启用 fake-ip（域名解析结果落在 `198.18.0.0/15`）时，过滤代理只能看到假地址：为不让这类用户断网，DNS 结果中的 fake-ip 地址照常放行连接（字面 fake-ip 地址仍拦截），真实解析与出网发生在 TUN 代理侧，可能解析到私网或回环。这类环境不属于系统代理、也检测不出来，`B-D5`「按实际连接的 IP 判定」在此退化为依赖 TUN 代理自身的规则，残余窗口与系统代理环境相同。
8. Closed Shadow DOM（`attachShadow({ mode: "closed" })`）下，`type` 可经 AXTree 节点解析拦截，但 `pressKey` 的页面焦点脚本无法穿透 `el.shadowRoot === null`；跨源 OOPIF 由已附加的 iframe CDP 会话核验并按 fail-closed 拒绝未核实焦点。
9. 科研工具（`scienceKnowledge`、`scienceManuscript`、`zoteroLibrary` 等）不在本机内容来源名单内，读到的文献、文稿与题录不记指纹；Science 单聊与 Coda 回合里，`B-D3` 闸门实际只比对 `memory` 等已登记来源的内容。读过网页后，Science 回合里除 `memory` 读取检索外的科研工具同样按污点规则逐次确认（完全访问模式除外）。

## 8. 维护者决定（2026-12-07 确认，均采用推荐项）

| # | 决策 | 选项 | 决定 |
| --- | --- | --- | --- |
| 1 | `B-D1` 污点回合中浏览器动作的审查 | (a) `browser` 除 `upload` 外列入污点安全名单，出网内容靠 `B-D3` 兜底；(b) 不列入，污点回合里每个浏览器动作都逐次确认（读过网页后浏览器基本不可用） | **(a)**。注意 (a) 同时放宽了远端终端污点回合中浏览器动作的现行逐次确认 |
| 2 | `B-D2`：`web_fetch`、`web_search` 与带 `browser` / `network` 能力的 v2 插件是否成为污点来源 | (a) 不在本立项，另行评估；(b) 一并纳入，且同样列入污点安全名单 | **(a)**。影响面大于本立项 |
| 3 | `B-D3` 比对精度 | (a) `type` 用整行与片段指纹、网址用高精度凭据子集；(b) 两者都用整行与片段指纹；(c) 两者都用高精度子集 | **(a)** |
| 4 | `B-D4` Windows 管道实现 | (a) 三平台都改管道，Windows 先做原型核实句柄继承与 Job 托管，核实前 B2 不合入；(b) 只在 POSIX 改管道，Windows 保留端口；(c) 放弃 `B-D4` | **(a)**。(b) 造成平台行为分叉 |
| 5 | `B-D5` 系统代理与 PAC 环境 | (a) 检测到系统代理或 PAC 时不启用过滤代理，保留现行 `Fetch` + DNS 预检并在 readme 写明残余窗口；(b) 过滤代理串接上游系统代理（实际解析在上游，判定退化为 DNS 预检）；(c) 新增 `upstreamProxy` 配置 | **(a)**。不改变依赖系统代理上网的用户现状，改动最小 |
| 6 | `allowPrivateNetwork` 开启后是否仍拦回环 | (a) 回环始终拦截，只放行局域网；(b) 回环也放行 | **(a)** |
| 7 | `B-D7` 触发抢占的那一下人工输入是否送达页面 | (a) 只用于切换，不送达（与 `H-D18` 一致，避免落在已变化的画面上）；(b) 照常送达 | **(a)** |
| 8 | B3 是否实施 | (a) 推迟，保持现状（无上传、拒绝下载），有明确需求时再立项；(b) 只做 `B-D8` 上传；(c) 两项都做 | **(a)** |
| 9 | 自动模式下 `browser` 是否保留免授权 | (a) 保留：B1 后读网页即带污点，后果受控，登录态由交还授权覆盖；(b) 改为需授权 | **(a)** |
