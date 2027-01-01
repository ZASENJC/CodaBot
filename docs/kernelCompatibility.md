# Harness 本机内核更新与兼容

KM5–KM8 已合入 `dev`。已验证 Codex 更新提醒、独立 npm 目录中的升级与回退及反馈入库。已确认客户端能下载内核兼容清单、验证签名并写入缓存。桌面确认更新、反馈表单完整提交、登录后会话和真机可信接力仍待验收。安装与切换基础见[内核管理](./harnessKernelManagerDesign.md)，适用范围见[外部内核](./rules/harness.md#本机内核管理)。

## KM5 发现、更新和反馈

电脑启动后异步发现已安装的内核，运行期间每六小时检查官方版本。自动检查与提醒分别可关，手动检查绕过缓存。区分已装版本、官方发布、渠道可达版本和 Coda 推荐版本。设置入口与内核选择处标记更新，同一版本只主动提醒一次，用户可以忽略。外部更新后重新探测，手动更新沿用本机确认、安装渠道、占用检查与完成后复核。界面显示更新日志、当前限制和可用操作。

Codex、Antigravity、Claude Code、Grok Build 按已识别的原渠道更新。dsh 能看到上游发布，安装和更新优先使用有效签名清单中受支持的推荐版，否则取[支持版本表](./harnessDshDesign.md#42-探测与版本q7)首项。依赖新版分叉接口的 dsh 随客户端适配，旧客户端仍按自己的基线和有效清单判断。官方 ACP 目录按登记内容指纹确认变更。自定义程序没有可核实的分发来源时仍走清单。远程主机上的 CLI 继续由用户管理。

设置、连接或操作失败处可发起兼容反馈。预填版本、平台、渠道、功能和故障阶段，用户可以补充新增功能的需求、预览并明确提交。公开同步与附加日志各自选择。聚合问题时保留受影响版本，排除工程、对话、凭据和原始协议载荷。

版本查询集中在 [releases.rs](../crates/codaRuntime/src/routes/harnessKernels/releases.rs)。Homebrew 按安装项查，WinGet 只处理自己安装的 Grok Build，官方自更新程序仍自行决定最终版本。Claude Code 原生安装展示官方最新发布，实际更新遵循 CLI 自己的通道。仅更新已装的 Claude Code 和 Grok Build。更新任务使用用户刚看过的程序位置、来源、原版本与目标版本指纹。上次版本记录只在当前应用进程有效。

提醒由[桌面宿主](../apps/desktop/ui/src/lib/kernelUpdates.ts)统一发出，偏好保存在应用设置。通过内核设置的更多菜单、连接失败提示、回合错误和内核操作面板可打开[反馈表单](../apps/desktop/ui/src/lib/kernelFeedback.ts)。兼容反馈默认不带日志，所有反馈的公开同步改由用户勾选。沿用[反馈服务](../services/feedback/readme.md)的报告格式。

## KM6 按能力启用功能

本机内核运行中变为不可用时，Harness 保留对话、待处理的授权和停止入口。明确不兼容的候选版本不主动提醒更新。受管 dsh 安装和连接共用握手检查，插件操作在准备依赖后复核实际版本，每次调用前再检查清单。

Rust 宿主区分已验证兼容、基本兼容、尚未验证、部分兼容与不兼容。版本和可执行文件探测只说明程序是否可用。建连后按协议声明和实际响应更新能力，版本或连接切换后重新判断。现有控件可表达的模型、命令、选项沿用动态目录。缺失可选能力时仅限制相应操作。权限、身份、路径和历史格式无法确认时保留保护性拒绝。

桌面设置负责升级，Harness、Science 和 Bot 在各自支持的内核上共用实际运行限制。可信接力只消费主机允许的会话能力，不取得管理权限。跨端数据沿用[共享契约](./developerWhitepaper.md#34-重新生成跨端契约类型与校验要求)。

[兼容判断](../crates/codaLocalKernel/src/compatibility.rs)按实际连接记录不支持的功能。CLI 存在时先显示尚未验证，完成握手后只把同版且仍在线的连接计作基本兼容。agy 未声明分叉，或内核明确返回分叉或插话方法不存在时，只在受影响的连接停用该功能。会话快照和 `acp.session.compatibility` 事件同步限制。Codex 返回不支持额度查询时关闭对应入口。遇到未知的客户端请求仍返回不支持，界面提供反馈。断线或换版后不再使用旧连接的判断。模型、命令、技能和普通配置的已有动态目录继续使用，通用 ACP 不放开权限模式。

[桌面设置](../apps/desktop/ui/src/components/settings/panels/kernels.vue)分别显示已安装和候选版本的兼容状态。iOS 与 iPadOS 在可信接力的内核选择中标注不兼容或部分兼容，管理操作仅在电脑上提供。

## KM7 独立兼容清单

沿用桌面更新源与现有签名信任根。清单按内核和精确版本表达验证结果、推荐版本、已知限制、最低客户端版本和已实现的兼容处理。只接受有限数据，不能提供脚本、安装命令、地址或权限。客户端检查签名、用途、格式、有效期和修订顺序后原子保存。离线复用有效缓存，无可用清单时保留内置基线。新增的 dsh 放行范围限已验证条目。区分已安装版本和候选版本，在更新和会话执行处分别判断。

清单文件为 `kernelCompatibility.sig.json`，复用桌面模块更新源、签名信封和 16 KiB 上限。签名内 `kind` 为 `kernelCompatibility`，`schema` 为 1。`revision` 是单调递增的正整数，`issued`、`expires` 是 Unix 秒，有效期最多 31 天。客户端在启动时从数据目录 `harness/kernels` 恢复，联网检查时刷新。已过期的缓存仍用于记住修订下限。无有效缓存时使用内置版本表。

[共享结构](../packages/contracts/src/clientPolicy.ts)的 `entries` 按专用内核和精确版本去重。`verified`、`partial`、`blocked` 分别表示已验证、部分兼容、不兼容。`disabled` 只识别 `fork`、`steering`、`usage`。`minimumClient` 按 Coda 发布版本比较。推荐版本由 `recommended` 指定，dsh 优先使用受支持的推荐版本，其他内核展示建议，升级依旧由原渠道决定。

[构建入口](../apps/desktop/shell/scripts/packKernelCompatibility.ts)读取环境变量 `CODA_KERNEL_MANIFEST` 指定的 JSON，在 `CODA_KERNEL_OUTPUT` 目录生成签名文件，使用现有桌面签名配置。规则见[内核兼容清单](./rules/harness.md#内核兼容清单)。

## KM8 上游跟踪与维护

维护者侧按发布渠道收集版本、变更说明和公开的接口差异，标出受影响的适配器及建议核对项。报告与用户反馈辅助定位，验证结论由维护者确认。纯版本适配发布签名数据，协议或交互变化随客户端发布。维护工具、环境配置和运维步骤留在私有运维目录。

### 适配关注点

| 上游 | 对照内容 | Coda 入口 |
| --- | --- | --- |
| Codex | app-server 协议定义、线程、审批人、回合、插话、子代理 | [会话中枢](../crates/codaLocalKernel/src/codex/hub.rs)、[审批映射](./harnessCodexDesign.md#22-会话恢复与性能)与[模型目录](../crates/codaLocalKernel/src/codex/catalog.rs) |
| Antigravity | ACP 命令、握手扩展、会话分叉和后台任务 | [供应商](../crates/codaLocalKernel/src/acp/agy.rs)与[协议映射](../crates/codaLocalKernel/src/acp/mapper.rs) |
| DeepSeek Harness | 版本、模型路由、插件、会话日志、分叉和权限预设 | [dsh 设计](./harnessDshDesign.md)与[会话插件](../crates/codaLocalKernel/assets/dsh/codaSession.mjs) |
| Claude Code | 双向 stream-json、授权回执、身份和续接 | [专用适配器](../crates/codaLocalKernel/src/acp/claude.rs) |
| Grok Build | agent stdio、模型选择、认证与提问 | [专用适配器](../crates/codaLocalKernel/src/acp/grok.rs) |
| 通用 ACP | 官方目录登记指纹、握手和历史能力 | [登记](../crates/codaRuntime/src/routes/harnessKernels/registry.rs)与[适配器](../crates/codaLocalKernel/src/acp/generic.rs) |
| 远程 TUI | 屏幕、授权对话框、输入框与日志解析 | [终端视图](./harnessTermViewDesign.md) |

先区分仅新增字段、可选能力缺失和不兼容变更。按受影响渠道核对原生与模型桥、会话中途换版、授权取消、资源清理和跨端续接。已有数据能表达的结论采用独立清单，改动协议和界面时更新所有适用端及契约。相关约束见[清单规则](./rules/harness.md#内核兼容清单)。

## 验收范围

- 核对自动检查、忽略、停用、手动刷新、渠道变化、占用拒绝与升级失败时的保留行为。
- 核对新增或缺失能力、旧接口回退、授权拒绝、历史续接、各适用端呈现与反馈预览。
- 核对签名用途、旧修订、过期、缓存损坏、断网与不支持的版本，区分已验证和仅能连接。
- 核对上游变更发现、差异报告、兼容清单构建与现有发版入口。实际运行与未验项随阶段记录。
