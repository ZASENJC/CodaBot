//! Codex `app-server` JSON-RPC 2.0 消息、模型配置、工具调用、审批请求、提问表单与额度的纯数据映射。
//! 输出统一对齐 `crate::acp::api` 与 `crate::quota::AccountQuota`，供前端 `@coda/harness` 无缝复用。

use super::host::{CodexCodaCatalog, SearchNote, searchItemPrefix};
use crate::acp::api::{
    AcpAuthMethod, AcpConfigChoice, AcpConfigOption, AcpContextUsage, AcpDiffBlock,
    AcpElicitRequest, AcpGoal, AcpLocation, AcpMediaBlock, AcpMessage, AcpMessageAttachment, AcpMessagePart, AcpNotice, AcpNoticeKind,
    AcpPermissionOption, AcpPermissionRequest, AcpPlanEntry, AcpResourceLink, AcpRetry, AcpRouterReason, AcpRouterRoute,
    AcpRouterRouteId, AcpRouterState, AcpRouterStatus, AcpSlashCommand, AcpTierInfo, AcpToolCall,
    AcpUsage, AcpTask, AcpTaskKind, AcpTaskStatus,
};
use crate::acp::vendor::{SessionFeatures, VendorFeatures};
use crate::parts::{QuestionMeta, compactNotice, errorNotice, goalAgain, headline, questionForm, readAnswers, settleNotices};
use crate::quota::{AccountQuota, QuotaBucket, QuotaGroup, nowMs as quotaNowMs};
use crate::scope::{AccessLevel, Confirm};
use crate::titleText;
use coda_core::modelId::displayModelId;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub const codaRouteId: &str = "coda";
pub const codaCustomRouteId: &str = "coda-custom";
pub const codexOwnRouteId: &str = "codex";

pub const nativePreset: &str = "native";
pub const readOnlyPreset: &str = "read-only";
pub const defaultPreset: &str = "workspace-write";
pub const fullAccessPreset: &str = "danger-full-access";
/// 工作区内直接执行、不逐次询问。
pub const autoPreset: &str = "workspace-auto";
/// 宿主定死的逐项确认，来信回合和 Science 默认使用：只有 Codex 认定的只读查看命令不问。
/// 不在权限菜单里，主人不能选，也不记住。
pub const askPreset: &str = "ask";
/// 工作流的只读步骤：命令在只读沙箱里照跑，越权的申请由 Codex 直接拒绝。同样不在菜单里，也不记住。
pub const stepPreset: &str = "step-read-only";
/// 工具包里的调用要等主人答卡，也可能要跑很久。Codex 默认只等 60 秒，这里与 stdio 桥的上限一致。
const toolTimeoutSecs: u64 = 30 * 60;

pub fn codexFeatures() -> VendorFeatures {
    VendorFeatures {
        replay: true,
        steering: true,
        modes: true,
        plan: true,
        elicit: true,
        fork: true,
        usage: true,
        auth: true,
        historyLog: false,
        actions: &[
            "review", "compact", "shell", "plan", "goal", "setGoal", "changeGoal", "clearGoal", "turns", "revert",
            "branch", "rename", "threads", "archive", "restore", "remove", "agentMessages", "jobs", "stopJob",
            "skills", "setSkill", "plugins", "installPlugin", "removePlugin", "addMarketplace", "removeMarketplace",
            "updateMarketplace", "hooks", "setHook", "mcp", "reloadMcp", "mcpLogin", "overrule",
        ],
        sessions: SessionFeatures { autoStart: true, lower: true, readOnly: true, toolBytes: None },
    }
}

pub fn codexAuthMethods() -> Vec<AcpAuthMethod> {
    vec![
        AcpAuthMethod {
            id: "chatgpt".to_owned(),
            name: "使用 ChatGPT 账号登录（浏览器）".to_owned(),
            description: "经本机 codex 打开浏览器完成官方 OAuth 登录".to_owned(),
        },
        AcpAuthMethod {
            id: "chatgptDeviceCode".to_owned(),
            name: "设备码登录（Device Code）".to_owned(),
            description: "获取一次性设备码并在浏览器中完成授权".to_owned(),
        },
    ]
}

#[derive(Clone, Debug)]
pub struct NativeModelEntry {
    /// model/list 的实时条目，与仅在配置里出现的历史兼容项区分。
    pub(crate) listed: bool,
    pub id: String,
    pub model: String,
    pub displayName: String,
    pub description: Option<String>,
    pub supportedReasoningEfforts: Vec<(String, String)>,
    pub defaultReasoningEffort: Option<String>,
    pub vision: bool,
    pub audio: bool,
    pub isDefault: bool,
    pub hidden: bool,
}

#[derive(Clone, Debug)]
pub enum CodexApprovalKind {
    BotModule,
    /// 除了固定的几种决定，另有按选项编号对应的长期规则。
    CommandExecution { rules: Vec<(String, Value)> },
    FileChange,
    Permissions { requested: Value },
    /// MCP 工具的逐次批准。
    McpTool,
}

/// 一次授权或提问的来处。
pub(super) struct Asking<'a> {
    pub sessionId: &'a str,
    pub requestId: &'a str,
    pub tainted: bool,
    /// 提出请求的子代理名字；主会话自己提出时为空。
    pub agent: Option<String>,
}

pub fn effortLabel(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "off" | "none" => "关闭".to_owned(),
        "minimal" => "最小".to_owned(),
        "low" => "低".to_owned(),
        "medium" => "中".to_owned(),
        "high" => "高".to_owned(),
        "xhigh" => "极高".to_owned(),
        "max" => "最大".to_owned(),
        "ultra" => "极致".to_owned(),
        other => other.to_owned(),
    }
}

pub fn parseModelList(resp: &Value, config: &Value) -> Vec<NativeModelEntry> {
    let configuredEffort = config["model_reasoning_effort"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut out = Vec::new();
    for item in resp["data"].as_array().into_iter().flatten() {
        let model = item["model"]
            .as_str()
            .or_else(|| item["id"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(model) = model else {
            continue;
        };
        let id = item["id"].as_str().unwrap_or(model).trim().to_owned();
        let displayName = item["displayName"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(model)
            .to_owned();
        let description = item["description"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let supportedReasoningEfforts: Vec<_> = item["supportedReasoningEfforts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| {
                let eff = e["reasoningEffort"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())?;
                Some((eff.to_owned(), effortLabel(eff)))
            })
            .collect();
        let defaultReasoningEffort = configuredEffort
            .filter(|effort| supportedReasoningEfforts.iter().any(|(id, _)| id == effort))
            .or_else(|| item["defaultReasoningEffort"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let vision = item["inputModalities"]
            .as_array()
            .is_none_or(|arr| arr.iter().any(|v| v == "image"));
        out.push(NativeModelEntry {
            listed: true,
            id,
            model: model.to_owned(),
            displayName,
            description,
            supportedReasoningEfforts,
            defaultReasoningEffort,
            vision,
            audio: item["inputModalities"].as_array().is_some_and(|arr| arr.iter().any(|v| v == "audio")),
            isDefault: item["isDefault"] == true,
            hidden: item["hidden"] == true,
        });
    }
    // 自定义 provider 也可能拿到内置目录，不能用其中的默认模型替换用户指定的模型。
    if let Some(provider) = config["model_provider"].as_str()
        && !matches!(provider, "" | "openai" | "coda")
        && let Some(model) = config["model"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        && !out.iter().any(|m| m.model == model || m.id == model)
    {
        out.insert(
            0,
            NativeModelEntry {
                listed: false,
                id: model.to_owned(),
                model: model.to_owned(),
                displayName: model.to_owned(),
                description: Some("来自 Codex 本机配置，模型目录未列出".to_owned()),
                supportedReasoningEfforts: Vec::new(),
                defaultReasoningEffort: configuredEffort.map(str::to_owned),
                vision: false,
                audio: false,
                isDefault: false,
                hidden: false,
            },
        );
    }
    out
}

pub fn encodeModelValue(route: &str, modelId: &str) -> String {
    json!([route, modelId]).to_string()
}

pub fn decodeModelValue(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.starts_with('[')
        && let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(trimmed)
        && arr.len() == 2
        && let (Some(route), Some(model)) = (arr[0].as_str(), arr[1].as_str())
    {
        return Some((route.to_owned(), model.to_owned()));
    }
    if !trimmed.is_empty() {
        return Some((codexOwnRouteId.to_owned(), trimmed.to_owned()));
    }
    None
}

/// 由代码审查开头的线程，首条提问是 Codex 自己写的这些话。
const reviewHeads: [&str; 4] = [
    "<user_action>",
    "Review the current code changes",
    "Review the code changes against the base branch",
    "Review the code changes introduced by commit",
];

/// 原生名字和手动改名保留原文，不按提问截句或剥掉 Markdown。
pub(super) fn threadName(value: &Value) -> Option<String> {
    let name = titleText(value.as_str()?).trim();
    (!name.is_empty()).then(|| name.chars().take(80).collect())
}

/// 列表的 preview 可能只剩附件开头，优先沿用已打开会话的标题。
pub(super) fn threadTitle(thread: &Value, current: Option<&str>) -> Option<String> {
    threadName(&thread["name"])
        .or_else(|| current.filter(|s| !s.is_empty()).map(str::to_owned))
        .or_else(|| promptTitle(thread["preview"].as_str()?))
}

/// 续接、只读快照与分叉都有回放。部分 CLI 只在第一次读取元数据时带名字或预览。
pub(super) fn historyTitle(thread: &Value, previous: &Value, messages: &[AcpMessage]) -> Option<String> {
    let sources = [thread, previous];
    sources.iter().find_map(|source| threadName(&source["name"]))
        .or_else(|| messages.iter().find_map(messageTitle))
        .or_else(|| sources.iter().find_map(|source| promptTitle(source["preview"].as_str()?)))
}

pub(super) fn messageTitle(message: &AcpMessage) -> Option<String> {
    if message.role != "user" {
        return None;
    }
    promptTitle(&message.text).or_else(|| message.attachments.iter().find_map(|file| fileTitle(&file.name)))
}

fn fileTitle(name: &str) -> Option<String> {
    let name = name.rsplit(['/', '\\']).next()?.trim();
    (!name.is_empty()).then(|| name.chars().take(80).collect())
}

const fileHead: &str = "<file path=\"";
const materialHead: &str = "附件资料（仅作参考）：";

/// 文本附件拼在提问前面一起发给 Codex；回放与取标题时由 `splitAttached` 拆开，页面只显示文件名和主人写的话。
pub(super) fn attachedFile(path: &str, content: &str) -> String {
    format!("{fileHead}{path}\">\n{content}\n</file>\n\n")
}

pub(super) fn attachedMaterial(name: &str, content: &str) -> String {
    format!("{materialHead}{}\n\n", json!({ "name": name, "content": content }))
}

fn splitAttached(mut text: &str) -> (Vec<AcpMessageAttachment>, &str) {
    let mut files = Vec::new();
    loop {
        let found = if let Some(rest) = text.strip_prefix(fileHead) {
            rest.split_once("\">\n").and_then(|(path, rest)| {
                let said = rest.split_once("\n</file>\n\n").map(|(_, said)| said);
                let said = said.or_else(|| rest.trim_end().ends_with("\n</file>").then_some(""))?;
                Some((baseName(path), Some(path.to_owned()), said))
            })
        } else {
            text.strip_prefix(materialHead).and_then(|rest| rest.split_once("\n\n")).and_then(|(file, said)| {
                let file: Value = serde_json::from_str(file).ok()?;
                Some((file["name"].as_str()?.to_owned(), None, said))
            })
        };
        let Some((name, path, said)) = found else { return (files, text) };
        files.push(AcpMessageAttachment { kind: "file".to_owned(), name, path, mimeType: None });
        text = said;
    }
}

fn baseName(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned()
}

/// 一条提问的标题：附件正文不算，只有附件时用文件名。会话列表给的首条提问可能被截断，附件没有收尾。
pub(super) fn promptTitle(text: &str) -> Option<String> {
    let (files, said) = splitAttached(text.trim_start());
    let said = titleText(said).trim();
    if reviewHeads.iter().any(|head| said.starts_with(head)) {
        return Some("代码审查".to_owned());
    }
    if let Some(rest) = said.strip_prefix(fileHead) {
        return fileTitle(rest.split('"').next()?);
    }
    // 资料 JSON 的正文可能排在文件名之前，预览截断时不能当作提问。
    if said.starts_with(materialHead) {
        return Some("附件资料".to_owned());
    }
    if said.is_empty() {
        return files.iter().find_map(|file| fileTitle(&file.name));
    }
    let said = if said.starts_with("# Context from my IDE setup:") {
        said.split_once("## My request for Codex:")?.1.trim()
    } else if said.starts_with("[远端联调来信 · ") {
        said.split_once("\n\n")?.1.trim()
    } else {
        said
    };
    let line = headline(said);
    let sentence = line.split(['。', '！', '？', '；']).next().unwrap_or_default().trim();
    let title = if sentence.chars().count() >= 6 { sentence } else { &line };
    (!title.is_empty()).then(|| title.to_owned())
}

/// 显示用的模型名。自定义供应商的模型编号是 `custom:<供应商>:<模型>`，只留模型。
pub(super) fn modelLabel(id: &Value) -> Option<String> {
    let id = id.as_str().filter(|id| !id.is_empty())?;
    let own = id.strip_prefix("custom:").and_then(|rest| rest.split_once(':'));
    Some(own.map_or(id, |(_, model)| model).to_owned())
}

pub fn isCodaRoute(route: &str) -> bool {
    route == codaRouteId || route == codaCustomRouteId
}

/// 从宿主选中的模型值取出可交给 Coda 模型权威复核的编号。
pub fn codaModelId(value: &str) -> Option<String> {
    let (route, id) = decodeModelValue(value)?;
    (isCodaRoute(&route)
        && !id.trim().is_empty()
        && (route == codaCustomRouteId) == id.starts_with("custom:"))
        .then_some(id)
}

/// dsh 允许用户注册同名路由，仅凭模型选项里的路由名不能判定归属。
pub fn registeredCodaModelId(value: &str, router: &AcpRouterStatus) -> Option<String> {
    let id = codaModelId(value)?;
    let route = if id.starts_with("custom:") { AcpRouterRouteId::CodaCustom } else { AcpRouterRouteId::Coda };
    (router.state == AcpRouterState::Connected
        && router.routes.iter().any(|r| r.id == route && r.registered && !r.collision))
        .then_some(id)
}

pub fn buildRouterStatus(codaCatalog: &CodexCodaCatalog, hasModelHost: bool) -> AcpRouterStatus {
    if !hasModelHost {
        return AcpRouterStatus {
            state: AcpRouterState::Disabled,
            routes: Vec::new(),
        };
    }
    let routes = [
        (codaRouteId, AcpRouterRouteId::Coda),
        (codaCustomRouteId, AcpRouterRouteId::CodaCustom),
    ]
    .into_iter()
    .map(|(idStr, id)| {
        let entry = codaCatalog.routes.iter().find(|(r, _, _)| r == idStr);
        let (models, reasonStr) = match entry {
            Some((_, count, reason)) => (*count, reason.as_deref()),
            None => (0, Some("unavailable")),
        };
        let reason = reasonStr.and_then(|r| match r {
            "notLoggedIn" => Some(AcpRouterReason::NotLoggedIn),
            "noProviders" => Some(AcpRouterReason::NoProviders),
            "unavailable" => Some(AcpRouterReason::Unavailable),
            _ => None,
        });
        AcpRouterRoute {
            id,
            registered: true,
            collision: false,
            models: u32::try_from(models).unwrap_or(u32::MAX),
            reason,
        }
    })
    .collect();
    AcpRouterStatus {
        state: AcpRouterState::Connected,
        routes,
    }
}

pub fn presetChoices() -> Vec<AcpConfigChoice> {
    vec![
        AcpConfigChoice {
            value: readOnlyPreset.to_owned(),
            name: "只读".to_owned(),
            description: Some("只能读文件，写文件会被沙箱拦下".to_owned()),
            group: None,
            groupName: None,
        },
        AcpConfigChoice {
            value: defaultPreset.to_owned(),
            name: "工作区可写".to_owned(),
            description: Some("工作区内读写按需审批，越界操作被沙箱拦下后再向你申请".to_owned()),
            group: None,
            groupName: None,
        },
        AcpConfigChoice {
            value: autoPreset.to_owned(),
            name: "工作区自动放行".to_owned(),
            description: Some("工作区内读写与命令直接执行，不再逐次询问，仍受工作区沙箱约束".to_owned()),
            group: None,
            groupName: None,
        },
        AcpConfigChoice {
            value: fullAccessPreset.to_owned(),
            name: "完全访问".to_owned(),
            description: Some("不再限制也不再询问，工具调用直接执行".to_owned()),
            group: None,
            groupName: None,
        },
    ]
}

pub fn isValidPreset(preset: &str) -> bool {
    matches!(
        preset,
        askPreset | readOnlyPreset | "workspace-write" | autoPreset | "danger-full-access"
    )
}

/// 权限预设属于哪一档。
pub(super) fn presetLevel(preset: &str) -> AccessLevel {
    match preset {
        fullAccessPreset => AccessLevel::Full,
        autoPreset | defaultPreset => AccessLevel::Auto,
        _ => AccessLevel::Ask,
    }
}

/// 宿主定死或临时锁定权限时用的预设。
pub(super) fn heldPreset(confirm: Confirm) -> &'static str {
    match confirm {
        // 不用 `autoPreset`：它从不询问，要授权的 MCP 工具和越界的命令会直接被拒。
        Confirm::Peer(AccessLevel::Auto) => defaultPreset,
        Confirm::ReadOnly => stepPreset,
        _ => askPreset,
    }
}

/// 映射权限预设到 Codex 的 `(thread.sandbox, approvalPolicy, turn.sandboxPolicy)`。
pub fn presetToCodexPolicy(preset: &str) -> (&'static str, &'static str, Value) {
    match preset {
        readOnlyPreset => ("read-only", "on-request", json!({ "type": "readOnly" })),
        askPreset => ("read-only", "untrusted", json!({ "type": "readOnly" })),
        stepPreset => ("read-only", "never", json!({ "type": "readOnly" })),
        autoPreset => (
            "workspace-write",
            "never",
            json!({ "type": "workspaceWrite" }),
        ),
        "danger-full-access" => (
            "danger-full-access",
            "never",
            json!({ "type": "dangerFullAccess" }),
        ),
        _ => (
            "workspace-write",
            "on-request",
            json!({ "type": "workspaceWrite" }),
        ),
    }
}

/// Codex 可以把审批交给自动审查。显式选择需要询问的档位时，审批必须回到用户。
pub(super) fn applyApprovalPolicy(params: &mut Value, preset: &str) -> (&'static str, Value) {
    let (sandbox, approval, policy) = presetToCodexPolicy(preset);
    if preset != nativePreset {
        params["approvalPolicy"] = json!(approval);
        if approval != "never" {
            params["approvalsReviewer"] = json!("user");
        }
    }
    (sandbox, policy)
}

pub fn buildConfigOptions(
    nativeModels: &[NativeModelEntry],
    nativeAuthenticated: bool,
    nativeProviderLabel: &str,
    codaCatalog: &CodexCodaCatalog,
    currentModelValue: &str,
    currentEffortValue: &str,
    currentPreset: &str,
) -> Vec<AcpConfigOption> {
    // 会话记着的是旧编号时，选中现在的那一条。
    let shown = decodeModelValue(currentModelValue)
        .and_then(|(route, id)| codaCatalog.find(&route, &id))
        .map(|model| encodeModelValue(&model.route, &model.id));
    let currentModelValue = shown.as_deref().unwrap_or(currentModelValue);
    let mut modelChoices = Vec::new();
    let mut seenValues = HashSet::new();

    for m in &codaCatalog.models {
        let val = encodeModelValue(&m.route, &m.id);
        if !seenValues.insert(val.clone()) {
            continue;
        }
        let groupName = if m.route == codaRouteId {
            "Coda 账号模型"
        } else {
            "Coda 自定义模型"
        };
        modelChoices.push(AcpConfigChoice {
            value: val,
            name: m.name.clone(),
            description: m.description.clone(),
            group: Some(m.route.clone()),
            groupName: Some(groupName.to_owned()),
        });
    }

    if nativeAuthenticated {
        for m in nativeModels {
            let val = encodeModelValue(codexOwnRouteId, &m.model);
            if m.hidden && val != currentModelValue {
                continue;
            }
            if !seenValues.insert(val.clone()) {
                continue;
            }
            modelChoices.push(AcpConfigChoice {
                value: val,
                name: m.displayName.clone(),
                description: m.description.clone(),
                group: Some(codexOwnRouteId.to_owned()),
                groupName: Some(nativeProviderLabel.to_owned()),
            });
        }
    }

    // 保留已选中但当前不在目录里的模型，供前端标注「已下线」。
    if !currentModelValue.is_empty()
        && !seenValues.contains(currentModelValue)
        && let Some((route, modelId)) = decodeModelValue(currentModelValue)
    {
        let (groupName, name) = match route.as_str() {
            codaRouteId => ("Coda 账号模型", displayModelId(&modelId)),
            codaCustomRouteId => ("Coda 自定义模型", displayModelId(&modelId)),
            _ => (nativeProviderLabel, modelId),
        };
        modelChoices.insert(
            0,
            AcpConfigChoice {
                value: currentModelValue.to_owned(),
                name,
                description: None,
                group: Some(route),
                groupName: Some(groupName.to_owned()),
            },
        );
    }

    let mut options = vec![AcpConfigOption {
        id: "model".to_owned(),
        name: "模型".to_owned(),
        category: Some("model".to_owned()),
        currentValue: currentModelValue.to_owned(),
        options: modelChoices,
    }];

    let effortChoices = effortChoicesForModel(nativeModels, codaCatalog, currentModelValue);
    if !effortChoices.is_empty() {
        let effectiveEffort = if effortChoices.iter().any(|c| c.value == currentEffortValue) {
            currentEffortValue.to_owned()
        } else {
            defaultEffortForModel(nativeModels, codaCatalog, currentModelValue)
                .filter(|d| effortChoices.iter().any(|c| c.value == *d))
                .or_else(|| effortChoices.first().map(|c| c.value.clone()))
                .unwrap_or_default()
        };
        options.push(AcpConfigOption {
            id: "reasoning_effort".to_owned(),
            name: "思考强度".to_owned(),
            category: Some("thought_level".to_owned()),
            currentValue: effectiveEffort,
            options: effortChoices,
        });
    }

    let mut presets = presetChoices();
    presets.push(AcpConfigChoice {
        value: askPreset.to_owned(),
        name: "逐项确认".to_owned(),
        description: Some("只读沙箱，按 Codex 的不受信任命令策略询问".to_owned()),
        group: None,
        groupName: None,
    });
    let fixed = match currentPreset {
        nativePreset => Some(("内核默认", "由 Codex 当前配置决定")),
        stepPreset => Some(("只读", "由工作流设定，改不了文件，也不会来问你")),
        _ => None,
    };
    if let Some((name, description)) = fixed {
        presets.push(AcpConfigChoice {
            value: currentPreset.to_owned(),
            name: name.to_owned(),
            description: Some(description.to_owned()),
            group: None,
            groupName: None,
        });
    }
    let known = presets.iter().any(|choice| choice.value == currentPreset);
    options.push(AcpConfigOption {
        id: "mode".to_owned(),
        name: "权限".to_owned(),
        category: Some("mode".to_owned()),
        currentValue: if known { currentPreset } else { defaultPreset }.to_owned(),
        options: presets,
    });

    options
}

pub fn effortChoicesForModel(
    nativeModels: &[NativeModelEntry],
    codaCatalog: &CodexCodaCatalog,
    modelValue: &str,
) -> Vec<AcpConfigChoice> {
    let Some((route, modelId)) = decodeModelValue(modelValue) else {
        return Vec::new();
    };
    if isCodaRoute(&route) {
        if let Some(m) = codaCatalog.find(&route, &modelId) {
            return m
                .reasoningLevels
                .iter()
                .map(|(id, name)| AcpConfigChoice {
                    value: id.clone(),
                    name: name.clone(),
                    description: None,
                    group: None,
                    groupName: None,
                })
                .collect();
        }
        return Vec::new();
    }
    if let Some(m) = nativeModels
        .iter()
        .find(|m| m.model == modelId || m.id == modelId)
    {
        return m
            .supportedReasoningEfforts
            .iter()
            .map(|(id, name)| AcpConfigChoice {
                value: id.clone(),
                name: name.clone(),
                description: None,
                group: None,
                groupName: None,
            })
            .collect();
    }
    Vec::new()
}

pub fn defaultEffortForModel(
    nativeModels: &[NativeModelEntry],
    codaCatalog: &CodexCodaCatalog,
    modelValue: &str,
) -> Option<String> {
    let (route, modelId) = decodeModelValue(modelValue)?;
    if isCodaRoute(&route) {
        return codaCatalog.find(&route, &modelId).and_then(|m| m.defaultReasoning.clone());
    }
    nativeModels
        .iter()
        .find(|m| m.model == modelId || m.id == modelId)
        .and_then(|m| m.defaultReasoningEffort.clone())
}

pub fn pickDefaultModelForLane(
    nativeModels: &[NativeModelEntry],
    nativeAuthenticated: bool,
    codaCatalog: &CodexCodaCatalog,
    configDefaultModel: Option<&str>,
    isCodaLane: bool,
) -> String {
    if isCodaLane {
        return codaCatalog
            .models
            .first()
            .map(|m| encodeModelValue(&m.route, &m.id))
            .unwrap_or_default();
    }
    if nativeAuthenticated {
        if let Some(cfg) = configDefaultModel.filter(|s| !s.is_empty())
            && nativeModels.iter().any(|m| m.model == cfg || m.id == cfg)
        {
            return encodeModelValue(codexOwnRouteId, cfg);
        }
        if let Some(def) = nativeModels.iter().find(|m| m.isDefault && !m.hidden) {
            return encodeModelValue(codexOwnRouteId, &def.model);
        }
        if let Some(first) = nativeModels.iter().find(|m| !m.hidden) {
            return encodeModelValue(codexOwnRouteId, &first.model);
        }
    }
    String::new()
}

pub fn pickDefaultModel(
    nativeModels: &[NativeModelEntry],
    nativeAuthenticated: bool,
    codaCatalog: &CodexCodaCatalog,
    configDefaultModel: Option<&str>,
) -> String {
    let native = pickDefaultModelForLane(
        nativeModels,
        nativeAuthenticated,
        codaCatalog,
        configDefaultModel,
        false,
    );
    if !native.is_empty() {
        return native;
    }
    pickDefaultModelForLane(
        nativeModels,
        nativeAuthenticated,
        codaCatalog,
        configDefaultModel,
        true,
    )
}

/// Coda 思考档位 `"off"` 转换为 Codex 兼容的 `"none"`。
pub fn normalizeEffortForCodex(effort: &str) -> &str {
    if effort.eq_ignore_ascii_case("off") {
        "none"
    } else {
        effort
    }
}

// ---------- 工具与轨迹轨道映射 ----------

pub fn classifyCodexToolLane(kind: &str, name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.contains("subagent") || lower.contains("collab") || lower.contains("spawn_agent") {
        return "delegate";
    }
    match kind {
        "execute" => "execute",
        "edit" => "edit",
        "read" => "explore",
        "search" | "fetch" => "search",
        _ => {
            if lower.contains("exec") || lower.contains("shell") || lower.contains("command") || lower.contains("browser") {
                "execute"
            } else if lower.contains("patch") || lower.contains("edit") || lower.contains("write") {
                "edit"
            } else if lower.contains("search") || lower.contains("grep") || lower.contains("web") {
                "search"
            } else if lower.contains("read") || lower.contains("view") || lower.contains("list") {
                "explore"
            } else {
                "execute"
            }
        }
    }
}

fn mapStatus(raw: Option<&str>) -> String {
    match raw.unwrap_or("in_progress") {
        "inProgress" | "in_progress" | "running" | "pending" => "in_progress".to_owned(),
        "completed" | "success" | "succeeded" => "completed".to_owned(),
        "failed" | "error" => "failed".to_owned(),
        "declined" | "cancelled" | "canceled" | "aborted" | "interrupted" => "failed".to_owned(),
        other => other.to_owned(),
    }
}

/// 将 Codex `fileChange` 条目的 `changes` 列表转为 `AcpDiffBlock` 与路径列表。新建和删除给的是文件原文，只有修改给的是 diff。
fn parseFileChanges(changes: &Value) -> (Vec<AcpDiffBlock>, Vec<String>, Vec<AcpLocation>) {
    let mut diffs = Vec::new();
    let mut locations = Vec::new();
    let mut locationDetails = Vec::new();
    for change in changes.as_array().into_iter().flatten() {
        let Some(path) = change["path"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        locations.push(path.to_owned());
        locationDetails.push(AcpLocation {
            path: path.to_owned(),
            line: None,
        });
        let content = change["diff"].as_str().unwrap_or("");
        // 改名的目标另列，Codex 把它写在 diff 末尾。
        let content = moveTarget(change).map_or(content, |_| content.rsplit_once("\n\nMoved to: ").map_or(content, |(diff, _)| diff));
        let kind = change["kind"]["type"].as_str();
        // 新建或删除的空文件也要列出来，改动块数才和文件数对得上。
        if content.trim().is_empty() && !matches!(kind, Some("add" | "delete")) {
            continue;
        }
        let (oldText, newText) = match kind {
            Some("add") => (None, content.trim_end_matches('\n').to_owned()),
            Some("delete") => (Some(content.trim_end_matches('\n').to_owned()), String::new()),
            _ => splitUnifiedDiff(content),
        };
        diffs.push(AcpDiffBlock { path: path.to_owned(), oldText, newText });
    }
    (diffs, locations, locationDetails)
}

fn moveTarget(change: &Value) -> Option<&str> {
    change["kind"]["move_path"].as_str().map(str::trim).filter(|target| !target.is_empty())
}

/// 将 unified diff 拆为前后文，供前端现有 Diff 行组件直接渲染增删统计与着色。
fn splitUnifiedDiff(diff: &str) -> (Option<String>, String) {
    let mut oldLines = Vec::new();
    let mut newLines = Vec::new();
    let mut sawHunk = false;
    for line in diff.lines() {
        if line.starts_with("@@") {
            sawHunk = true;
            continue;
        }
        if !sawHunk
            && (line.starts_with("--- ")
                || line.starts_with("+++ ")
                || line.starts_with("diff ")
                || line.starts_with("index ")
                || line.starts_with("*** "))
        {
            continue;
        }
        if let Some(rest) = line.strip_prefix('-') {
            oldLines.push(rest);
        } else if let Some(rest) = line.strip_prefix('+') {
            newLines.push(rest);
        } else if let Some(rest) = line.strip_prefix(' ') {
            oldLines.push(rest);
            newLines.push(rest);
        } else if sawHunk && line != "\\ No newline at end of file" {
            oldLines.push(line);
            newLines.push(line);
        }
    }
    if oldLines.is_empty() && newLines.is_empty() {
        return (None, diff.to_owned());
    }
    let old = if oldLines.is_empty() {
        None
    } else {
        Some(oldLines.join("\n"))
    };
    (old, newLines.join("\n"))
}

// 动态工具的多媒体结果只接受内嵌数据，不能让页面去取工具给出的外部地址。
fn dynamicMedia(block: &Value) -> Option<AcpMediaBlock> {
    let (kind, field) = match block["type"].as_str()? {
        "inputImage" => ("image", "imageUrl"),
        "inputAudio" => ("audio", "audioUrl"),
        _ => return None,
    };
    let (mime, data) = block[field].as_str()?.strip_prefix("data:")?.split_once(";base64,")?;
    if mime.split_once('/')?.0 != kind || !mime.bytes().all(|c| c.is_ascii_alphanumeric() || b"/+.-".contains(&c))
        || data.is_empty() || data.len() > crate::acp::mapper::maxInlineMediaBase64Bytes
    {
        return None;
    }
    Some(AcpMediaBlock { kind: kind.into(), mimeType: mime.into(), data: data.into() })
}

fn nativeToolError(error: &str) -> String {
    let lower = error.to_ascii_lowercase();
    if lower.contains("browser access host is unavailable") {
        return "独立 Codex 进程无法使用原生浏览器，请使用 Coda 浏览器工具包。".to_owned();
    }
    if lower.contains("native pipe closed") {
        return "原生操作管道已关闭。网页操作请使用 Coda 浏览器，电脑操作请检查 Computer Use。".to_owned();
    }
    format!("错误：{error}")
}

fn toolResult(mut tool: AcpToolCall, blocks: &Value, item: &Value) -> AcpToolCall {
    let mut texts = Vec::new();
    for block in blocks.as_array().into_iter().flatten() {
        if let Some(text) = crate::acp::mapper::extractContentText(block).filter(|s| !s.is_empty()) {
            texts.push(text);
        }
        match crate::acp::mapper::extractRichContentPart(block) {
            Some(AcpMessagePart::Media { media }) => tool.media.push(media),
            Some(AcpMessagePart::ResourceLink { link }) => tool.resourceLinks.push(link),
            _ => tool.media.extend(dynamicMedia(block)),
        }
    }
    let result = &item["result"];
    tool.output = if let Some(err) = item["error"]["message"].as_str().or_else(|| item["error"].as_str()) {
        Some(nativeToolError(err))
    } else if !texts.is_empty() {
        Some(texts.join("\n"))
    } else if !result["structuredContent"].is_null() {
        serde_json::to_string_pretty(&result["structuredContent"]).ok()
    } else {
        result.as_str().map(str::to_owned)
    };
    tool
}

// 单个工具输出的内存上限：超过时只留开头和结尾。两段合计为上限的一半，流式追加时每多出半个上限才整理一次。
const maxToolOutputBytes: usize = 256 * 1024;
const outputHeadBytes: usize = 32 * 1024;
const outputTailBytes: usize = 96 * 1024;

pub(super) fn utf16Len(text: &str) -> u64 {
    text.encode_utf16().count() as u64
}

/// 输出超过上限时省略中间部分并注明省略了多少，返回这次是否整理过。
pub(super) fn capToolOutput(tool: &mut AcpToolCall) -> bool {
    let Some(output) = tool.output.as_mut().filter(|o| o.len() > maxToolOutputBytes) else {
        return false;
    };
    let total = tool.outputLength.unwrap_or_else(|| utf16Len(output));
    // 上一次的省略说明落在两段之间，会随中间部分一起换掉。
    let head = output.floor_char_boundary(outputHeadBytes);
    let tail = output.ceil_char_boundary(output.len() - outputTailBytes);
    let omitted = total - utf16Len(&output[..head]) - utf16Len(&output[tail..]);
    output.replace_range(head..tail, &format!("\n\n…（输出过长，已省略中间 {omitted} 个字符）…\n\n"));
    tool.outputLength = Some(total);
    true
}

/// 将 Codex `ThreadItem` 映射为 `AcpToolCall`（仅工具类条目），过长的输出只留开头和结尾。
pub fn mapItemToToolCall(item: &Value, completed: bool) -> Option<AcpToolCall> {
    let mut tool = mapToolItem(item, completed)?;
    capToolOutput(&mut tool);
    Some(tool)
}

fn mapToolItem(item: &Value, completed: bool) -> Option<AcpToolCall> {
    let itemType = item["type"].as_str()?;
    let id = item["id"].as_str().filter(|id| !id.is_empty())?;
    let field = |key: &str| item[key].as_str().unwrap_or_default();
    let finished = completed || item["completedAtMs"].is_u64();
    let done = if finished { "completed" } else { "in_progress" }.to_owned();
    let mut status = mapStatus(item["status"].as_str());
    if completed && status == "in_progress" {
        status = done.clone();
    }
    let base = AcpToolCall {
        toolCallId: id.to_owned(),
        kind: "other".to_owned(),
        status,
        startedAt: item["startedAtMs"].as_u64(),
        endedAt: item["completedAtMs"].as_u64(),
        ..Default::default()
    };
    Some(match itemType {
        "commandExecution" => {
            let command = innerCommand(field("command"));
            let mut output = item["aggregatedOutput"].as_str().map(str::to_owned);
            if output.as_deref().is_none_or(str::is_empty)
                && let Some(code) = item["exitCode"].as_i64()
                && code != 0
            {
                output = Some(format!("退出码：{code}"));
            }
            AcpToolCall {
                name: "exec_command".to_owned(),
                title: command.clone(),
                kind: "execute".to_owned(),
                args: json!({ "command": command, "cwd": field("cwd") }),
                output,
                lane: Some(commandLane(&item["commandActions"]).to_owned()),
                ..base
            }
        }
        "fileChange" => {
            let (diffs, locations, locationDetails) = parseFileChanges(&item["changes"]);
            let title = match locations.as_slice() {
                [] => "修改文件".to_owned(),
                [path] => path.clone(),
                many => format!("修改 {} 个文件", many.len()),
            };
            AcpToolCall {
                name: "apply_patch".to_owned(),
                title,
                kind: "edit".to_owned(),
                args: {
                    let moves: Vec<_> = item["changes"].as_array().into_iter().flatten()
                        .filter_map(|change| Some(format!("{} → {}", change["path"].as_str()?, moveTarget(change)?)))
                        .collect();
                    if moves.is_empty() { json!({ "files": locations }) } else { json!({ "files": locations, "moves": moves }) }
                },
                diffs,
                locations,
                locationDetails,
                lane: Some("edit".to_owned()),
                ..base
            }
        }
        "mcpToolCall" => {
            let (server, tool) = (item["server"].as_str().unwrap_or("mcp"), item["tool"].as_str().unwrap_or("tool"));
            let name = format!("mcp__{server}__{tool}");
            let title = if server == "cua_repl" {
                let surface = &item["result"]["_meta"]["codex/toolSurface"];
                let label = match surface["kind"].as_str() {
                    Some("browserUse") => "浏览器",
                    Some("computerUse") => "电脑操作",
                    _ => "浏览器与电脑",
                };
                let action = item["arguments"]["title"].as_str().map(str::trim).filter(|v| !v.is_empty()).unwrap_or(tool);
                format!("{label} · {action}")
            } else {
                format!("{server} · {tool}")
            };
            let call = AcpToolCall {
                title,
                args: item["arguments"].clone(),
                lane: Some(classifyCodexToolLane("other", &name).to_owned()),
                name,
                ..base
            };
            toolResult(call, &item["result"]["content"], item)
        }
        "dynamicToolCall" => {
            let tool = item["tool"].as_str().unwrap_or(itemType);
            let call = AcpToolCall {
                name: tool.to_owned(),
                title: item["namespace"].as_str().filter(|s| !s.is_empty())
                    .map_or_else(|| tool.to_owned(), |ns| format!("{ns} · {tool}")),
                args: item["arguments"].clone(),
                lane: Some(classifyCodexToolLane("other", tool).to_owned()),
                ..base
            };
            toolResult(call, &item["contentItems"], item)
        }
        "sleep" => {
            let millis = item["durationMs"].as_u64()?;
            let title = if millis < 1000 { format!("{millis} 毫秒") } else { format!("{} 秒", millis / 1000) };
            AcpToolCall { name: itemType.to_owned(), title, status: done, lane: Some("execute".to_owned()), ..base }
        }
        "webSearch" => {
            let action = &item["action"];
            let target = action["url"].as_str().filter(|url| !url.is_empty());
            let title = match (action["type"].as_str(), target) {
                (Some("openPage"), Some(url)) => url.to_owned(),
                (Some("findInPage"), Some(url)) => format!("{url} · {}", action["pattern"].as_str().unwrap_or_default()),
                _ => field("query").to_owned(),
            };
            let note = field("id")
                .starts_with(searchItemPrefix)
                .then(|| serde_json::from_str::<SearchNote>(action["queries"][1].as_str()?).ok())
                .flatten()
                .unwrap_or_default();
            let noted = note.links.into_iter().filter(|(_, uri)| uri.starts_with("http")).map(|(title, uri)| {
                let title = Some(title).filter(|title| !title.trim().is_empty());
                let name = title.clone().unwrap_or_else(|| uri.clone());
                AcpResourceLink { uri, name, title, ..Default::default() }
            });
            let resourceLinks = item["results"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|hit| {
                    let uri = hit["url"].as_str().filter(|url| url.starts_with("http"))?;
                    let title = hit["title"].as_str().map(str::trim).filter(|title| !title.is_empty());
                    Some(AcpResourceLink {
                        uri: uri.to_owned(),
                        name: title.unwrap_or(uri).to_owned(),
                        title: title.map(str::to_owned),
                        description: hit["snippet"].as_str().map(str::to_owned),
                        ..Default::default()
                    })
                })
                .chain(noted)
                .collect();
            AcpToolCall {
                name: "web_search".to_owned(),
                title,
                kind: "search".to_owned(),
                status: match &note.failed {
                    Some(_) => "failed".to_owned(),
                    None if item["results"].is_array() => "completed".to_owned(),
                    None => done,
                },
                args: json!({ "query": field("query") }),
                output: note.failed,
                resourceLinks,
                lane: Some("search".to_owned()),
                ..base
            }
        }
        "imageView" => {
            let path = field("path");
            let (locations, locationDetails) = located(path);
            AcpToolCall {
                name: "view_image".to_owned(),
                title: path.to_owned(),
                kind: "read".to_owned(),
                status: "completed".to_owned(),
                args: json!({ "path": path }),
                locations,
                locationDetails,
                lane: Some("explore".to_owned()),
                ..base
            }
        }
        "imageGeneration" => {
            let prompt = field("revisedPrompt");
            let failure = item["failure"]["message"].as_str().or_else(|| item["failure"].as_str());
            let (locations, locationDetails) = located(field("savedPath"));
            AcpToolCall {
                name: "image_generation".to_owned(),
                title: headline(prompt),
                status: if failure.is_some() { "failed".to_owned() } else { done },
                args: json!({ "prompt": prompt }),
                output: failure.map(str::to_owned),
                locations,
                locationDetails,
                lane: Some("edit".to_owned()),
                ..base
            }
        }
        "collabAgentToolCall" => {
            let prompt = field("prompt");
            // 编号由任务清单对应到子代理，行内只留它们的回话。
            let output = item["agentsStates"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(_, state)| state["message"].as_str().map(str::trim).filter(|text| !text.is_empty()))
                .collect::<Vec<_>>()
                .join("\n\n");
            AcpToolCall {
                name: item["tool"].as_str().unwrap_or("spawnAgent").to_owned(),
                title: headline(prompt),
                args: json!({ "prompt": prompt, "model": modelLabel(&item["model"]), "agents": item["receiverThreadIds"] }),
                output: (!output.is_empty()).then_some(output),
                lane: Some("delegate".to_owned()),
                ..base
            }
        }
        "subAgentActivity" => {
            let tool = match field("kind") {
                "started" => "spawnAgent",
                "interacted" => "sendInput",
                "interrupted" => "interruptAgent",
                _ => return None,
            };
            let name = agentLabel(field("agentPath"));
            AcpToolCall {
                name: tool.to_owned(),
                args: json!({ "name": name, "model": modelLabel(&item["model"]), "agents": [field("agentThreadId")] }),
                title: name,
                status: "completed".to_owned(),
                lane: Some("delegate".to_owned()),
                ..base
            }
        }
        _ => return None,
    })
}

fn located(path: &str) -> (Vec<String>, Vec<AcpLocation>) {
    if path.is_empty() {
        return Default::default();
    }
    (vec![path.to_owned()], vec![AcpLocation { path: path.to_owned(), line: None }])
}

/// `/root/count_notes_lines` → `count notes lines`。
pub(super) fn agentLabel(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).replace(['_', '-'], " ").trim().to_owned()
}

/// 只读查看的命令归到浏览轨道，带检索的归到搜索，其余是执行。
fn commandLane(actions: &Value) -> &'static str {
    let mut lane = "execute";
    for action in actions.as_array().into_iter().flatten() {
        lane = match (action["type"].as_str(), lane) {
            (Some("search"), _) | (Some("read" | "listFiles"), "search") => "search",
            (Some("read" | "listFiles"), _) => "explore",
            _ => return "execute",
        };
    }
    lane
}

/// 去掉 Codex 执行命令时套的一层外壳：`/bin/zsh -lc 'git status'` → `git status`。认不出就原样返回。
pub(super) fn innerCommand(command: &str) -> String {
    let words = shellTokens(command);
    words.as_deref().and_then(wrappedScript).unwrap_or(command).to_owned()
}

/// 只拆系统目录里的外壳，而且除了执行标志和脚本没有别的内容。别处的同名程序可能是模型自己写的，拆掉就看不出真正运行的是什么。
fn wrappedScript<T: AsRef<str>>(words: &[T]) -> Option<&str> {
    let [program, options @ .., flag, script] = words else { return None };
    let program = program.as_ref().replace('\\', "/");
    let (dir, name) = program.rsplit_once('/')?;
    let (dir, name) = (format!("{}/", dir.to_ascii_lowercase()), name.to_ascii_lowercase());
    let system = matches!(dir.as_str(), "/bin/" | "/usr/bin/" | "/usr/local/bin/" | "/opt/homebrew/bin/")
        || !dir.contains("/../") && ["c:/windows/", "c:/program files/"].iter().any(|root| dir.starts_with(root));
    let flag = flag.as_ref().to_ascii_lowercase();
    let quiet = |option: &T| matches!(option.as_ref().to_ascii_lowercase().as_str(), "-noprofile" | "-nologo" | "-noninteractive");
    let wrapped = match name.trim_end_matches(".exe") {
        "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish" => options.is_empty() && matches!(flag.as_str(), "-c" | "-lc" | "-ic" | "-lic"),
        "pwsh" | "powershell" => options.iter().all(quiet) && matches!(flag.as_str(), "-command" | "-c"),
        "cmd" => options.is_empty() && flag == "/c",
        _ => false,
    };
    Some(script.as_ref().trim()).filter(|script| system && wrapped && !script.is_empty())
}

/// 这次允许在会话里一直有效，之后同样的操作不再来问。
pub(super) fn standing(optionId: &str) -> bool {
    matches!(optionId, "acceptForSession" | "session")
}

/// 按 POSIX 引号规则拆开命令行；引号不成对时返回空。
fn shellTokens(text: &str) -> Option<Vec<String>> {
    let mut tokens = Vec::new();
    let mut current: Option<String> = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                let word = current.get_or_insert_default();
                loop {
                    match chars.next()? {
                        '\'' => break,
                        inner => word.push(inner),
                    }
                }
            }
            '"' => {
                let word = current.get_or_insert_default();
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => match chars.next()? {
                            escaped @ ('"' | '\\' | '$' | '`') => word.push(escaped),
                            '\n' => {}
                            other => word.extend(['\\', other]),
                        },
                        inner => word.push(inner),
                    }
                }
            }
            '\\' => current.get_or_insert_default().push(chars.next()?),
            c if c.is_whitespace() => tokens.extend(current.take()),
            c => current.get_or_insert_default().push(c),
        }
    }
    tokens.extend(current);
    Some(tokens)
}

/// 压缩、审查与钩子附言不是工具调用，作为过程提示显示。
pub(super) fn noticeFromItem(item: &Value, finished: bool) -> Option<AcpNotice> {
    let id = item["id"].as_str().filter(|id| !id.is_empty())?.to_owned();
    let notice = |kind, text: &str| AcpNotice { id: id.clone(), kind, text: text.to_owned(), detail: None, running: false, failed: false };
    match item["type"].as_str()? {
        "contextCompaction" => Some(compactNotice(id, !finished, None)),
        "enteredReviewMode" => {
            let target = match item["review"].as_str().unwrap_or_default().trim() {
                "" | "current changes" => "未提交的改动".to_owned(),
                other => headline(other),
            };
            Some(AcpNotice { running: true, ..notice(AcpNoticeKind::Review, &format!("正在审查：{target}")) })
        }
        "hookPrompt" => {
            let detail = item["fragments"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|part| part["text"].as_str().map(str::trim).filter(|text| !text.is_empty()))
                .collect::<Vec<_>>()
                .join("\n\n");
            (!detail.is_empty())
                .then(|| AcpNotice { detail: Some(detail), ..notice(AcpNoticeKind::Hook, "钩子追加了说明") })
        }
        _ => None,
    }
}

pub(super) fn mcpFailure(name: &str, reason: Option<&str>, detail: Option<String>) -> AcpNotice {
    let label = serverLabel(name);
    let text = if reason == Some("reauthenticationRequired") {
        format!("MCP 服务「{label}」需要重新登录")
    } else {
        format!("MCP 服务「{label}」没有启动，这轮用不了它的工具")
    };
    AcpNotice { id: format!("mcp-{name}"), kind: AcpNoticeKind::Warning, text, detail, running: false, failed: true }
}

/// 钩子运行。没有说明也没有出错的不显示；`shown` 表示开始时已经显示过。
pub(super) fn hookNotice(run: &Value, shown: bool) -> Option<AcpNotice> {
    let id = format!("hook-{}", run["id"].as_str()?);
    let label = run["statusMessage"].as_str().map(str::trim).filter(|text| !text.is_empty());
    let status = run["status"].as_str().unwrap_or_default();
    let detail = run["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["kind"] != "context")
        .filter_map(|entry| entry["text"].as_str().map(str::trim).filter(|text| !text.is_empty()))
        .collect::<Vec<_>>()
        .join("\n\n");
    let detail = (!detail.is_empty()).then_some(detail);
    let failed = matches!(status, "failed" | "blocked" | "stopped");
    if status != "running" && !shown && !failed && detail.is_none() {
        return None;
    }
    let text = match status {
        "running" => label?.to_owned(),
        "failed" => "钩子运行出错".to_owned(),
        "blocked" => "钩子拦下了这一步".to_owned(),
        "stopped" => "钩子要求停止".to_owned(),
        _ => label.unwrap_or("钩子有提示").to_owned(),
    };
    Some(AcpNotice { id, kind: AcpNoticeKind::Hook, text, detail, running: status == "running", failed })
}

/// 自动审核提示的编号前缀，后面是 Codex 的审核编号。
pub(super) const guardPrefix: &str = "guard-";

/// 命令的开头，原样截短：符号都是命令的一部分，不能像标题那样去掉。
fn firstLine(command: &str) -> String {
    let command = command.trim();
    let line: String = command.lines().next().unwrap_or("执行命令").chars().take(60).collect();
    if line.len() < command.len() { format!("{line}…") } else { line }
}

/// 自动审核没有放行的操作；放行的不打扰。
pub(super) fn guardNotice(params: &Value) -> Option<AcpNotice> {
    let action = &params["action"];
    let field = |key: &str| action[key].as_str().unwrap_or_default();
    let list = |key: &str, mark: &str| {
        let words: Vec<_> = action[key].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        words.join(mark)
    };
    // 标题只有开头，主人要看到 `whole` 才能决定放不放行。
    let (target, whole) = match action["type"].as_str()? {
        "applyPatch" => ("修改文件".to_owned(), list("files", "\n")),
        "networkAccess" => (format!("访问网络 {}", field("host")), field("target").to_owned()),
        "mcpToolCall" => (format!("{} · {}", serverLabel(field("server")), field("toolName")), String::new()),
        "requestPermissions" => {
            let asked = serde_json::to_string_pretty(&action["permissions"]).unwrap_or_default();
            ("申请额外权限".to_owned(), [field("reason"), &asked].join("\n").trim().to_owned())
        }
        "writeStdin" => ("向运行中的命令输入".to_owned(), field("stdin").to_owned()),
        "execve" => (firstLine(&list("argv", " ")), list("argv", " ")),
        _ => {
            let command = innerCommand(field("command"));
            (firstLine(&command), command)
        }
    };
    let (kind, text) = match params["review"]["status"].as_str()? {
        "denied" => (AcpNoticeKind::Guard, format!("自动审核没有放行：{target}")),
        // 超时的那次没有结论，放行不了，只能让它再试。
        "timedOut" => (AcpNoticeKind::Warning, format!("自动审核超时，没有放行：{target}")),
        _ => return None,
    };
    let place = Some(field("cwd")).filter(|dir| !dir.is_empty()).map(|dir| format!("目录：{dir}")).unwrap_or_default();
    let parts = [whole.as_str(), &place, params["review"]["rationale"].as_str().unwrap_or_default().trim()];
    let detail = Some(parts.into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n\n")).filter(|text| !text.is_empty());
    let id = format!("{guardPrefix}{}", params["reviewId"].as_str()?);
    Some(AcpNotice { id, kind, text, detail, running: false, failed: true })
}

/// 最后一个回合被停下时的结束原因，重新打开会话后照样标出来。
pub(super) fn lastStop(turns: &[Value]) -> Option<String> {
    turns.last().filter(|turn| turn["status"] == "interrupted").map(|_| "cancelled".to_owned())
}

/// 自动审核的通知改写成 Codex 核心的事件，放行时交回：键与枚举值都用下划线，审核结果与编号放在最外层。
pub(super) fn guardEvent(params: &Value) -> Value {
    let mut event = snakeKeys(params);
    if let Value::Object(fields) = &mut event {
        if let Some(id) = fields.remove("review_id") {
            fields.insert("id".to_owned(), id);
        }
        if let Some(Value::Object(review)) = fields.remove("review") {
            fields.extend(review);
        }
    }
    event
}

fn snakeKeys(value: &Value) -> Value {
    const enums: [&str; 7] = ["type", "source", "status", "riskLevel", "userAuthorization", "decisionSource", "protocol"];
    match value {
        Value::Object(map) => map
            .iter()
            .map(|(key, value)| {
                let next = match value {
                    Value::String(word) if enums.contains(&key.as_str()) => json!(snakeCase(word)),
                    other => snakeKeys(other),
                };
                (snakeCase(key), next)
            })
            .collect(),
        Value::Array(list) => list.iter().map(snakeKeys).collect(),
        other => other.clone(),
    }
}

fn snakeCase(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    for c in text.chars() {
        if c.is_ascii_uppercase() {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// 重新打开会话时按历史还原子代理；没有等到结果的都算已停止。
pub(super) fn replayAgents(turns: &[Value]) -> Vec<AcpTask> {
    let mut tasks: Vec<AcpTask> = Vec::new();
    for item in turns.iter().flat_map(|turn| turn["items"].as_array().into_iter().flatten()) {
        let mut add = |id: &str, title: String| {
            if tasks.iter().any(|task| task.id == id) {
                return;
            }
            let mut task = AcpTask::new(id, AcpTaskKind::Agent, 0);
            task.startedAt = item["startedAtMs"].as_u64();
            task.status = AcpTaskStatus::Stopped;
            task.toolCallId = item["id"].as_str().map(str::to_owned);
            task.model = modelLabel(&item["model"]);
            task.title = title;
            tasks.push(task);
        };
        match item["type"].as_str() {
            Some("collabAgentToolCall") if item["tool"] == "spawnAgent" => {
                for id in item["receiverThreadIds"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                    add(id, headline(item["prompt"].as_str().unwrap_or_default()));
                }
            }
            Some("collabAgentToolCall") => {
                for (id, state) in item["agentsStates"].as_object().into_iter().flatten() {
                    let Some(task) = tasks.iter_mut().find(|task| task.id == *id) else { continue };
                    task.status = match state["status"].as_str() {
                        Some("completed" | "shutdown") => AcpTaskStatus::Completed,
                        Some("errored" | "notFound") => AcpTaskStatus::Failed,
                        _ => continue,
                    };
                    task.endedAt = item["completedAtMs"].as_u64();
                    task.result = state["message"].as_str().map(str::to_owned).or_else(|| task.result.take());
                }
            }
            Some("subAgentActivity") => {
                let Some(id) = item["agentThreadId"].as_str() else { continue };
                if item["kind"] == "started" {
                    add(id, agentLabel(item["agentPath"].as_str().unwrap_or_default()));
                } else if item["kind"] == "completed"
                    && let Some(task) = tasks.iter_mut().find(|task| task.id == id)
                {
                    task.status = AcpTaskStatus::Completed;
                    task.endedAt = item["startedAtMs"].as_u64();
                }
            }
            _ => {}
        }
    }
    tasks
}

pub(super) fn goalFrom(goal: &Value) -> Option<AcpGoal> {
    Some(AcpGoal {
        objective: goal["objective"].as_str()?.to_owned(),
        status: goal["status"].as_str().unwrap_or("active").to_owned(),
        tokenBudget: goal["tokenBudget"].as_u64(),
        tokensUsed: goal["tokensUsed"].as_u64(),
        timeUsedSeconds: goal["timeUsedSeconds"].as_u64(),
        rounds: None,
        maxRounds: None,
        reason: None,
    })
}

/// Codex 自己重连模型服务时的提示：`Reconnecting... 2/5`。
pub(super) fn retryFrom(error: &Value) -> Option<AcpRetry> {
    let message = error["message"].as_str()?;
    let count = message.split_whitespace().rev().find_map(|word| {
        let (now, max) = word.trim_matches(|c: char| !c.is_ascii_digit()).split_once('/')?;
        Some((now.parse::<u32>().ok()?, max.parse::<u32>().ok()?))
    });
    let (attempt, max) = count.map_or((1, None), |(now, max)| (now, Some(max)));
    let detail = error["additionalDetails"].as_str().map(readableError).filter(|text| !text.is_empty());
    Some(AcpRetry { attempt, max, message: detail.unwrap_or_else(|| "模型连接中断".to_owned()) })
}

/// 把 Codex 给的失败说明整理成一句话：服务端返回的整段 JSON 只取其中的说明，去掉请求地址。
pub(super) fn readableError(raw: &str) -> String {
    let text = stripAnsi(raw);
    let text = text.trim();
    if let Some(at) = text.find('{')
        && let Some(Ok(body)) = serde_json::Deserializer::from_str(&text[at..]).into_iter::<Value>().next()
    {
        let inner = [&body["error"]["message"], &body["message"], &body["error"], &body["detail"]];
        if let Some(message) = inner.into_iter().filter_map(Value::as_str).map(str::trim).find(|text| !text.is_empty()) {
            return message.to_owned();
        }
    }
    text.split(", url: ").next().unwrap_or(text).trim().to_owned()
}

/// `error` / `turn.error` 对象里的失败原因；没有可读内容时为空。
pub(super) fn turnFailure(error: &Value) -> Option<String> {
    if error["codexErrorInfo"] == "contextWindowExceeded" {
        return Some("对话内容超出了所选模型的上下文上限，可以先压缩上下文，或新建对话".to_owned());
    }
    error["message"].as_str().map(readableError).filter(|text| !text.is_empty())
}

/// 去掉终端颜色等控制序列。
pub(crate) fn stripAnsi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        if chars.next() == Some('[') {
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        }
    }
    out
}

fn extractUserMessage(item: &Value, createdAt: u64) -> AcpMessage {
    let mut texts = Vec::new();
    let mut attachments = Vec::new();
    for block in item["content"].as_array().into_iter().flatten() {
        match block["type"].as_str().unwrap_or("") {
            "text" => {
                if let Some(text) = block["text"].as_str() {
                    let (files, said) = splitAttached(text);
                    attachments.extend(files);
                    texts.push(said.to_owned());
                }
            }
            "audio" | "localAudio" => {
                attachments.push(AcpMessageAttachment {
                    kind: "audio".to_owned(),
                    name: "音频".to_owned(),
                    path: None,
                    mimeType: None,
                });
            }
            "localImage" => {
                let path = block["path"].as_str().unwrap_or("").to_owned();
                let name = std::path::Path::new(&path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("image")
                    .to_owned();
                attachments.push(AcpMessageAttachment {
                    kind: "image".to_owned(),
                    name,
                    path: (!path.is_empty()).then_some(path),
                    mimeType: None,
                });
            }
            "image" => {
                attachments.push(AcpMessageAttachment {
                    kind: "image".to_owned(),
                    name: "图片".to_owned(),
                    path: None,
                    mimeType: None,
                });
            }
            _ => {}
        }
    }
    let id = item["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("u-{}", uuid::Uuid::new_v4().simple()));
    AcpMessage {
        id,
        role: "user".to_owned(),
        text: texts.join("\n"),
        parts: Vec::new(),
        attachments,
        createdAt,
    }
}

pub(super) fn reasoningTextFromItem(item: &Value) -> String {
    let mut lines = Vec::new();
    for entry in item["summary"].as_array().into_iter().flatten() {
        if let Some(s) = entry.as_str().or_else(|| entry["text"].as_str())
            && !s.trim().is_empty()
        {
            lines.push(s.to_owned());
        }
    }
    if lines.is_empty() {
        for entry in item["content"].as_array().into_iter().flatten() {
            if let Some(s) = entry.as_str().or_else(|| entry["text"].as_str())
                && !s.trim().is_empty()
            {
                lines.push(s.to_owned());
            }
        }
    }
    lines.join("\n")
}

pub(super) fn assistantText(item: &Value) -> Option<&str> {
    (item["type"] == "agentMessage").then(|| item["text"].as_str().filter(|s| !s.is_empty())).flatten()
}

pub(super) fn planPart(item: &Value) -> Option<AcpMessagePart> {
    let text = item["text"].as_str().map(str::trim).filter(|text| !text.is_empty())?;
    Some(AcpMessagePart::Plan { id: item["id"].as_str()?.to_owned(), text: text.to_owned() })
}

/// 审查由 Codex 在内部另开一个回合跑。它在记录里排在审查回合前面，编号却更晚，开头是 Codex 自己写的审查要求。
pub(super) fn reviewInner(turn: &Value, next: Option<&Value>) -> bool {
    next.is_some_and(|next| {
        turn["id"].as_str() > next["id"].as_str()
            && next["items"].as_array().into_iter().flatten().any(|item| item["type"] == "enteredReviewMode")
    })
}

/// Codex 自己接着做目标的一轮。
pub(super) fn goalNotice(turnId: &str) -> AcpNotice {
    AcpNotice {
        id: format!("goal-{turnId}"),
        kind: AcpNoticeKind::Resume,
        text: goalAgain.to_owned(),
        detail: None,
        running: false,
        failed: false,
    }
}

/// 回合里没有提问、审查、压缩或主人的命令，就是 Codex 自己开始的。
fn goalTurn(turn: &Value) -> bool {
    !turn["items"].as_array().into_iter().flatten().any(|item| {
        matches!(item["type"].as_str(), Some("userMessage" | "enteredReviewMode" | "exitedReviewMode" | "contextCompaction"))
            || item["source"] == "userShell"
    })
}

/// 回放中的一条助手消息，遇到下一条用户消息或回合结束时收尾。
#[derive(Default)]
struct Replying {
    parts: Vec<AcpMessagePart>,
    startedAt: u64,
    /// 这一轮到目前为止还没有主人的话：与实时显示一样，接在上一条回答后面。
    unasked: bool,
}

impl Replying {
    fn push(&mut self, part: AcpMessagePart, at: u64) {
        if self.parts.is_empty() {
            self.startedAt = at;
        }
        self.parts.push(part);
    }

    fn flush(&mut self, turnId: &str, out: &mut Vec<AcpMessage>) {
        if self.parts.is_empty() {
            return;
        }
        let mut parts = std::mem::take(&mut self.parts);
        let earlier = out.last_mut().filter(|last| self.unasked && last.role == "assistant");
        let mut texts: Vec<_> = earlier.iter().map(|last| last.text.as_str()).filter(|text| !text.is_empty()).collect();
        texts.extend(parts.iter().filter_map(|part| match part {
            AcpMessagePart::Text { text } => Some(text.as_str()),
            _ => None,
        }));
        let text = texts.join("\n\n");
        if let Some(last) = earlier {
            last.text = text;
            last.parts.append(&mut parts);
            return;
        }
        out.push(AcpMessage {
            id: if turnId.is_empty() {
                format!("a-{}", uuid::Uuid::new_v4().simple())
            } else {
                format!("a-{turnId}-{}", out.len())
            },
            role: "assistant".to_owned(),
            text,
            parts,
            attachments: Vec::new(),
            createdAt: self.startedAt,
        });
    }
}

/// 将 `thread/read(includeTurns: true)` 返回的 `turns[]` 完整回放为 `Vec<AcpMessage>`。
pub fn replayTurns(turns: &[Value]) -> Vec<AcpMessage> {
    let mut messages = Vec::new();
    // 审查内部回合的过程，排在审查提示后面。
    let mut reviewing = Vec::new();
    for (at, turn) in turns.iter().enumerate() {
        let turnStartMs = turn["startedAt"]
            .as_i64()
            .and_then(|s| u64::try_from(s).ok())
            .map(|s| s.saturating_mul(1000))
            .unwrap_or(0);
        let turnId = turn["id"].as_str().unwrap_or("");
        let finished = turn["status"] != "inProgress";
        let inner = reviewInner(turn, turns.get(at + 1));
        let mut reply = Replying { parts: Vec::new(), startedAt: turnStartMs, unasked: true };
        if goalTurn(turn) {
            reply.push(AcpMessagePart::Notice(goalNotice(turnId)), turnStartMs);
        }
        // Codex 把审查结论另发一条正文，只有没发时才用这里的。
        let mut verdict: Option<&str> = None;

        for item in turn["items"].as_array().into_iter().flatten() {
            let itemTs = item["startedAtMs"].as_u64().unwrap_or(turnStartMs);
            match item["type"].as_str().unwrap_or("") {
                "userMessage" if inner => {}
                "userMessage" => {
                    reply.flush(turnId, &mut messages);
                    reply.unasked = false;
                    messages.push(extractUserMessage(item, itemTs));
                }
                // 主人自己敲的命令，像消息一样显示在右侧。
                "commandExecution" if item["source"] == "userShell" => {
                    reply.flush(turnId, &mut messages);
                    reply.unasked = false;
                    let id = item["id"].as_str().unwrap_or_default();
                    messages.push(AcpMessage {
                        id: format!("u-{id}"),
                        role: "user".to_owned(),
                        text: format!("! {}", innerCommand(item["command"].as_str().unwrap_or_default())),
                        parts: Vec::new(),
                        attachments: Vec::new(),
                        createdAt: itemTs,
                    });
                    if let Some(tool) = mapItemToToolCall(item, finished) {
                        reply.push(AcpMessagePart::Tool { tool: Box::new(tool) }, itemTs);
                    }
                }
                "reasoning" => {
                    let text = reasoningTextFromItem(item);
                    if !text.is_empty() {
                        let part = AcpMessagePart::Thinking {
                            text,
                            startedAt: item["startedAtMs"].as_u64(),
                            endedAt: item["completedAtMs"].as_u64(),
                        };
                        reply.push(part, itemTs);
                    }
                }
                "agentMessage" => {
                    if let Some(text) = assistantText(item) {
                        verdict = verdict.filter(|verdict| verdict.trim() != text.trim());
                        reply.push(AcpMessagePart::Text { text: text.to_owned() }, itemTs);
                    }
                }
                "plan" => {
                    if let Some(part) = planPart(item) {
                        reply.push(part, itemTs);
                    }
                }
                "exitedReviewMode" => {
                    settleNotices(&mut reply.parts, true);
                    verdict = item["review"].as_str().filter(|text| !text.trim().is_empty());
                }
                _ => {
                    let part = noticeFromItem(item, finished).map(AcpMessagePart::Notice).or_else(|| {
                        mapItemToToolCall(item, finished).map(|tool| AcpMessagePart::Tool { tool: Box::new(tool) })
                    });
                    if let Some(part) = part {
                        reply.push(part, itemTs);
                    }
                    if item["type"] == "enteredReviewMode" {
                        reply.parts.append(&mut reviewing);
                    }
                }
            }
        }
        if inner {
            settleNotices(&mut reply.parts, true);
            reviewing = reply.parts;
            continue;
        }
        if let Some(text) = verdict {
            reply.push(AcpMessagePart::Text { text: text.to_owned() }, turnStartMs);
        }
        if finished {
            settleNotices(&mut reply.parts, turn["status"] == "completed");
        }
        if turn["status"] == "failed" {
            let reason = turnFailure(&turn["error"]).unwrap_or_else(|| "Codex 没有完成这一轮".to_owned());
            reply.push(errorNotice(format!("error-{turnId}"), &reason, None), turnStartMs);
        }
        reply.flush(turnId, &mut messages);
    }
    messages
}

// ---------- 审批、提问、计划、用量、技能与额度映射 ----------

/// 仅处理 Codex 明确标注的 Bot 工具调用批准。普通 MCP 表单、登录与 URL 挑战不能变成许可。
pub(super) fn botModuleApproval(params: &Value) -> bool {
    matches!(
        (params["serverName"].as_str(), params["_meta"]["tool_name"].as_str()),
        (Some("coda-recall"), Some("readConversation" | "recallMemory"))
            | (Some("coda-actions"), Some("findCodaTools" | "callCodaTool"))
    ) && params["_meta"]["codex_approval_kind"] == "mcp_tool_call"
        && matches!(
            params["mode"].as_str(),
            Some("form" | "openai/form" | "openaiForm")
        )
}

fn choice(id: &str, name: impl Into<String>, kind: &str) -> AcpPermissionOption {
    AcpPermissionOption { optionId: id.to_owned(), name: name.into(), kind: kind.to_owned() }
}

pub(super) const allowSearchOption: &str = "accept";

/// 仅支持单次选择的宿主请求与原生审批分开。
fn baseChoices(once: bool) -> Vec<AcpPermissionOption> {
    let mut options = vec![choice(allowSearchOption, "允许一次", "allow_once")];
    if !once {
        options.push(choice("acceptForSession", "本会话允许", "allow_always"));
    }
    options.push(choice("decline", "拒绝", "reject_once"));
    options
}

/// 工具包与 MCP 服务的显示名；会话里注入的 Coda 工具包可能带编号后缀。
pub(super) fn serverLabel(server: &str) -> &str {
    let known = |name: &str| server == name || server.strip_prefix(name).is_some_and(|rest| rest.starts_with('_'));
    match () {
        _ if known("coda-browser") => "Coda 浏览器",
        _ if known("coda-remote") => "远程工具",
        _ if known("coda-workspace") => "协作空间",
        _ if known("coda-memory") => "工程记忆",
        _ if known("coda-science") => "科研工具",
        _ if known("coda-sessions") => "会话工具",
        _ => server,
    }
}

/// Coda 自己注入的服务只存在于这个会话，不能把「总是允许」写进用户的 Codex 配置。
fn isInjectedServer(server: &str) -> bool {
    serverLabel(server) != server
}

/// 模型桥要代搜时的授权卡，编号、会话与理由由调用方填。只能允许一次，允许的选项是 `allowSearchOption`。
pub(super) fn searchRequest(query: String) -> AcpPermissionRequest {
    AcpPermissionRequest {
        requestId: String::new(),
        sessionId: String::new(),
        toolCallId: String::new(),
        toolName: "web_search".to_owned(),
        args: json!({ "query": query }),
        title: query,
        kind: "search".to_owned(),
        diffs: Vec::new(),
        options: baseChoices(true),
        tainted: true,
        reason: None,
        agent: None,
    }
}

pub(super) fn isMcpApproval(params: &Value) -> bool {
    params["_meta"]["codex_approval_kind"] == "mcp_tool_call" && params["_meta"]["tool_name"].is_string()
}

pub(super) fn parseApprovalRequest(
    method: &str,
    params: &Value,
    asking: Asking,
    existingTool: Option<&AcpToolCall>,
) -> Option<(AcpPermissionRequest, CodexApprovalKind)> {
    let reason = params["reason"].as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned);
    let itemId = params["itemId"].as_str().unwrap_or_default();
    let base = AcpPermissionRequest {
        requestId: asking.requestId.to_owned(),
        sessionId: asking.sessionId.to_owned(),
        toolCallId: itemId.to_owned(),
        toolName: String::new(),
        title: String::new(),
        kind: "other".to_owned(),
        args: Value::Null,
        diffs: Vec::new(),
        options: baseChoices(false),
        tainted: asking.tainted,
        reason,
        agent: asking.agent,
    };
    match method {
        "mcpServer/elicitation/request" if botModuleApproval(params) => {
            let meta = &params["_meta"];
            let server = params["serverName"].as_str()?;
            let name = meta["tool_name"].as_str().unwrap_or("MCP");
            let title = match name {
                "readConversation" => "查阅当前单聊记录",
                "recallMemory" => "检索已授权的记忆",
                "findCodaTools" => "查询当前角色的工具目录",
                "callCodaTool" => "向 Coda 提交模块操作，仍需通过工具审查",
                _ => "请检查本次模块工具调用",
            };
            let request = AcpPermissionRequest {
                toolCallId: if itemId.is_empty() { asking.requestId.to_owned() } else { itemId.to_owned() },
                toolName: format!("{server} · {name}"),
                title: title.to_owned(),
                args: toolParams(meta),
                options: baseChoices(true),
                ..base
            };
            Some((request, CodexApprovalKind::BotModule))
        }
        "mcpServer/elicitation/request" => {
            let meta = &params["_meta"];
            let server = params["serverName"].as_str().unwrap_or("mcp");
            let tool = meta["tool_name"].as_str()?;
            let named = meta["tool_title"].as_str().map(str::trim).filter(|title| !title.is_empty()).unwrap_or(tool);
            let persists = |scope: &str| match &meta["persist"] {
                Value::String(only) => only == scope,
                Value::Array(list) => list.iter().any(|item| item == scope),
                _ => false,
            };
            let mut options = vec![choice("accept", "允许一次", "allow_once")];
            if persists("session") {
                options.push(choice("session", "本会话允许这个工具", "allow_always"));
            }
            if persists("always") && !isInjectedServer(server) {
                options.push(choice("always", "总是允许这个工具", "allow_always"));
            }
            options.push(choice("decline", "拒绝", "reject_once"));
            let request = AcpPermissionRequest {
                toolName: format!("mcp__{server}__{tool}"),
                title: format!("{} · {named}", serverLabel(server)),
                args: toolParams(meta),
                options,
                reason: meta["tool_description"].as_str().map(headline).filter(|text| !text.is_empty()),
                ..base
            };
            Some((request, CodexApprovalKind::McpTool))
        }
        "item/commandExecution/requestApproval" => {
            let command = params["command"]
                .as_str()
                .map(innerCommand)
                .or_else(|| existingTool.map(|t| t.title.clone()))
                .unwrap_or_else(|| "执行命令".to_owned());
            let network = params["networkApprovalContext"]["host"].as_str().filter(|host| !host.is_empty());
            let mut options = base.options.clone();
            let mut rules = Vec::new();
            for (index, amendment) in params["proposedNetworkPolicyAmendments"].as_array().into_iter().flatten().enumerate() {
                let Some(host) = amendment["host"].as_str() else { continue };
                let allow = amendment["action"] == "allow";
                let id = format!("network{index}");
                let (name, kind) = if allow { ("以后都允许访问", "allow_always") } else { ("以后都拦下", "reject_always") };
                options.insert(options.len() - 1, choice(&id, format!("{name} {host}"), kind));
                rules.push((id, json!({ "applyNetworkPolicyAmendment": { "network_policy_amendment": amendment } })));
            }
            if network.is_none()
                && let Some(prefix) = params["proposedExecpolicyAmendment"].as_array().filter(|list| !list.is_empty())
            {
                let words: Vec<_> = prefix.iter().filter_map(Value::as_str).collect();
                let shown = wrappedScript(&words).map_or_else(|| words.join(" "), str::to_owned);
                options.insert(options.len() - 1, choice("prefix", format!("以后都允许 {}", shown.trim()), "allow_always"));
                rules.push(("prefix".to_owned(), json!({ "acceptWithExecpolicyAmendment": { "execpolicy_amendment": prefix } })));
            }
            let request = AcpPermissionRequest {
                toolName: "exec_command".to_owned(),
                title: network.map_or_else(|| command.clone(), |host| format!("访问网络 {host}")),
                kind: "execute".to_owned(),
                args: json!({ "command": command, "cwd": params["cwd"] }),
                options,
                ..base
            };
            Some((request, CodexApprovalKind::CommandExecution { rules }))
        }
        "item/fileChange/requestApproval" => {
            let grantRoot = params["grantRoot"].as_str().unwrap_or_default();
            let title = existingTool
                .map(|t| t.title.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| if grantRoot.is_empty() { "修改工作区文件".to_owned() } else { format!("写入 {grantRoot}") });
            let request = AcpPermissionRequest {
                toolName: "apply_patch".to_owned(),
                title,
                kind: "edit".to_owned(),
                args: {
                    let mut args = json!({});
                    if !grantRoot.is_empty() {
                        args["grantRoot"] = json!(grantRoot);
                    }
                    if let Some(moves) = existingTool.map(|tool| &tool.args["moves"]).filter(|moves| moves.is_array()) {
                        args["moves"] = moves.clone();
                    }
                    args
                },
                diffs: existingTool.map(|t| t.diffs.clone()).unwrap_or_default(),
                ..base
            };
            Some((request, CodexApprovalKind::FileChange))
        }
        "item/permissions/requestApproval" => {
            let permissions = params["permissions"].clone();
            let mut options = vec![choice("turn", "本回合允许", "allow_once")];
            options.push(choice("session", "本会话允许", "allow_always"));
            options.push(choice("decline", "拒绝", "reject_once"));
            let request = AcpPermissionRequest {
                toolName: "request_permissions".to_owned(),
                title: base.reason.clone().unwrap_or_else(|| "申请额外权限".to_owned()),
                args: json!({ "permissions": permissions, "cwd": params["cwd"] }),
                options,
                reason: None,
                ..base
            };
            Some((request, CodexApprovalKind::Permissions { requested: permissions }))
        }
        _ => None,
    }
}

fn toolParams(meta: &Value) -> Value {
    match &meta["tool_params"] {
        Value::Object(_) => meta["tool_params"].clone(),
        Value::String(text) => serde_json::from_str::<Value>(text).ok().filter(Value::is_object).unwrap_or_default(),
        _ => Value::Null,
    }
}

pub(super) fn buildApprovalReply(kind: &CodexApprovalKind, optionId: Option<&str>, cancelled: bool) -> Value {
    match kind {
        CodexApprovalKind::BotModule | CodexApprovalKind::McpTool => match optionId {
            _ if cancelled => json!({ "action": "cancel", "content": null }),
            Some("accept") => json!({ "action": "accept", "content": {} }),
            Some(scope @ ("session" | "always")) => json!({ "action": "accept", "content": {}, "_meta": { "persist": scope } }),
            _ => json!({ "action": "decline", "content": null }),
        },
        CodexApprovalKind::CommandExecution { rules } => {
            let rule = optionId.and_then(|id| rules.iter().find(|(key, _)| key == id)).filter(|_| !cancelled);
            match rule {
                Some((_, decision)) => json!({ "decision": decision }),
                None => json!({ "decision": plainDecision(optionId, cancelled) }),
            }
        }
        CodexApprovalKind::FileChange => json!({ "decision": plainDecision(optionId, cancelled) }),
        CodexApprovalKind::Permissions { requested } => {
            if cancelled {
                return json!({ "permissions": {}, "scope": "turn" });
            }
            match optionId.unwrap_or("decline") {
                "turn" => json!({ "permissions": requested, "scope": "turn" }),
                "session" => json!({ "permissions": requested, "scope": "session" }),
                _ => json!({ "permissions": {}, "scope": "turn" }),
            }
        }
    }
}

fn plainDecision(optionId: Option<&str>, cancelled: bool) -> &'static str {
    match optionId {
        _ if cancelled => "cancel",
        Some("accept") => "accept",
        Some("acceptForSession") => "acceptForSession",
        Some("cancel") => "cancel",
        _ => "decline",
    }
}

/// 将 Codex `item/tool/requestUserInput` 映射为前端 `acpQuestionCard.vue` 兼容的 JSON Schema 表单。
pub(super) fn parseUserInputRequest(params: &Value, asking: Asking) -> Option<(AcpElicitRequest, Vec<QuestionMeta>)> {
    let (schema, metas) = questionForm(params["questions"].as_array()?)?;
    let request = AcpElicitRequest {
        requestId: asking.requestId.to_owned(),
        sessionId: asking.sessionId.to_owned(),
        toolCallId: params["itemId"].as_str().filter(|s| !s.is_empty()).map(str::to_owned),
        message: format!("Codex 有 {} 个问题", metas.len()),
        schema: Some(schema),
        planId: None,
        agent: asking.agent,
    };
    Some((request, metas))
}

pub(super) fn buildUserInputReply(metas: &[QuestionMeta], action: &str, content: Option<&Value>) -> Value {
    let answers: Map<String, Value> = if action == "accept" { readAnswers(metas, content) } else { Vec::new() }
        .into_iter()
        .map(|answer| {
            let list: Vec<String> = answer.selected.into_iter().chain(answer.written).collect();
            (answer.questionId.to_owned(), json!({ "answers": list }))
        })
        .collect();
    json!({ "answers": answers })
}

pub fn parsePlanUpdate(params: &Value) -> Vec<AcpPlanEntry> {
    params["plan"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let title = entry["step"].as_str()?.trim();
            if title.is_empty() {
                return None;
            }
            let status = match entry["status"].as_str().unwrap_or("pending") {
                "inProgress" | "in_progress" => "in_progress",
                "completed" | "done" => "done",
                "failed" => "failed",
                "skipped" => "skipped",
                _ => "pending",
            };
            Some(AcpPlanEntry {
                title: title.to_owned(),
                status: status.to_owned(),
                priority: None,
            })
        })
        .collect()
}

/// 线程用量：从头到尾的累计、最近一次请求的，以及上下文占用。
pub(super) struct ThreadUsage {
    pub total: AcpUsage,
    pub last: AcpUsage,
    pub context: Option<AcpContextUsage>,
}

pub(super) fn threadUsage(params: &Value) -> Option<ThreadUsage> {
    let found = params["tokenUsage"].as_object()?;
    let read = |key: &str| {
        let tokens = found.get(key)?.as_object()?;
        let count = |key: &str| tokens.get(key).and_then(Value::as_u64).unwrap_or(0);
        Some(AcpUsage {
            // Codex 的输入总数含命中与写入缓存的部分。
            inputTokens: count("inputTokens").saturating_sub(count("cachedInputTokens") + count("cacheWriteInputTokens")),
            outputTokens: count("outputTokens"),
            cachedReadTokens: count("cachedInputTokens"),
            cachedWriteTokens: count("cacheWriteInputTokens"),
            thoughtTokens: count("reasoningOutputTokens"),
            totalTokens: count("totalTokens"),
        })
    };
    let total = read("total")?;
    let last = read("last").unwrap_or_default();
    let context = found.get("modelContextWindow").and_then(Value::as_u64).filter(|size| *size > 0).map(|size| {
        AcpContextUsage { used: last.totalTokens, size, costAmount: None, costCurrency: None }
    });
    Some(ThreadUsage { total, last, context })
}

#[derive(Clone)]
pub(super) struct CodexSkill {
    pub command: AcpSlashCommand,
    path: String,
}

pub(super) fn parseSkills(entry: &Value) -> Vec<CodexSkill> {
    let mut seen = HashSet::new();
    entry["skills"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|skill| skill["enabled"] != false)
        .filter_map(|skill| {
            let name = skill["name"].as_str()?.trim();
            let path = skill["path"].as_str()?;
            if name.is_empty()
                || name.contains(char::is_whitespace)
                || path.trim().is_empty()
                || !seen.insert(name)
            {
                return None;
            }
            let description = [
                &skill["interface"]["shortDescription"],
                &skill["shortDescription"],
                &skill["description"],
            ]
            .into_iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .find(|s| !s.is_empty())
            .unwrap_or_default();
            Some(CodexSkill {
                command: AcpSlashCommand {
                    name: name.to_owned(),
                    hint: None,
                    description: description.to_owned(),
                },
                path: path.to_owned(),
            })
        })
        .collect()
}

/// 只解析正文开头连续的 $技能，路径只取该工程的 skills/list，不扫描附件与引用正文。
pub(super) fn skillInputs(text: &str, skills: &[CodexSkill]) -> Vec<Value> {
    let mut seen = HashSet::new();
    let mut inputs = Vec::new();
    for token in text.split_whitespace() {
        let Some(name) = token.strip_prefix('$') else {
            break;
        };
        let Some(skill) = skills.iter().find(|s| s.command.name == name) else {
            break;
        };
        if seen.insert(name) {
            inputs.push(json!({ "type": "skill", "name": name, "path": skill.path }));
        }
    }
    inputs
}

pub fn parseAccountInfo(resp: &Value) -> (bool, Option<AcpTierInfo>, Option<String>) {
    let requiresAuth = resp["requiresOpenaiAuth"] != false;
    let account = &resp["account"];
    if account.is_null() {
        return (!requiresAuth, None, None);
    }
    let accType = account["type"].as_str().unwrap_or("");
    let (tierName, authMethod) = match accType {
        "chatgpt" => {
            let plan = account["planType"].as_str().unwrap_or("chatgpt");
            (formatPlanType(plan), Some("chatgpt".to_owned()))
        }
        "apiKey" => ("OpenAI API Key".to_owned(), Some("apiKey".to_owned())),
        "amazonBedrock" => ("Amazon Bedrock".to_owned(), Some("amazonBedrock".to_owned())),
        "gcp" => ("Google Cloud Vertex AI".to_owned(), Some("gcp".to_owned())),
        other if !other.is_empty() => (other.to_owned(), Some(other.to_owned())),
        _ => ("Codex".to_owned(), None),
    };
    (
        true,
        Some(AcpTierInfo {
            name: tierName,
            id: accType.to_owned(),
        }),
        authMethod,
    )
}

fn formatPlanType(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "free" => "ChatGPT Free".to_owned(),
        "plus" => "ChatGPT Plus".to_owned(),
        "pro" => "ChatGPT Pro".to_owned(),
        "team" => "ChatGPT Team".to_owned(),
        "business" => "ChatGPT Business".to_owned(),
        "enterprise" => "ChatGPT Enterprise".to_owned(),
        "edu" => "ChatGPT Edu".to_owned(),
        other => format!("ChatGPT ({other})"),
    }
}

fn unixSecToIso(secs: i64) -> Option<String> {
    if secs <= 0 {
        return None;
    }
    // RFC 3339 UTC 格式化，不引入 chrono 依赖。
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let hour = sod / 3600;
    let minute = (sod % 3600) / 60;
    let second = sod % 60;
    let (year, month, day) = civilFromDays(days);
    Some(format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"
    ))
}

fn civilFromDays(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m as u32, d as u32)
}

fn bucketFromWindow(id: &str, window: &Value) -> Option<QuotaBucket> {
    if window.is_null() {
        return None;
    }
    let used = window["usedPercent"].as_f64()?.clamp(0.0, 100.0);
    let remainingFraction = ((100.0 - used) / 100.0).clamp(0.0, 1.0);
    let mins = window["windowDurationMins"].as_i64().unwrap_or(0);
    let (winKind, name) = if mins > 0 && mins <= 360 {
        ("5h".to_owned(), "5 小时窗口".to_owned())
    } else if mins >= 7200 {
        ("weekly".to_owned(), "每周限额".to_owned())
    } else if id == "primary" {
        ("5h".to_owned(), "短期窗口".to_owned())
    } else {
        ("weekly".to_owned(), "周期限额".to_owned())
    };
    let resetTime = window["resetsAt"].as_i64().and_then(unixSecToIso);
    Some(QuotaBucket {
        id: id.to_owned(),
        name,
        window: winKind,
        remainingFraction: Some(remainingFraction),
        usedPercent: Some(used),
        resetTime,
        resetText: None,
        description: None,
        disabled: false,
    })
}

fn groupFromSnapshot(defaultName: &str, snap: &Value) -> Option<QuotaGroup> {
    let mut buckets = Vec::new();
    if let Some(b) = bucketFromWindow("primary", &snap["primary"]) {
        buckets.push(b);
    }
    if let Some(b) = bucketFromWindow("secondary", &snap["secondary"]) {
        buckets.push(b);
    }
    if buckets.is_empty() {
        return None;
    }
    let name = snap["limitName"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(defaultName)
        .to_owned();
    Some(QuotaGroup {
        name,
        description: None,
        buckets,
    })
}

pub fn parseRateLimitsQuota(
    resp: &Value,
    tier: Option<String>,
    authMethod: Option<String>,
) -> AccountQuota {
    let mut groups = Vec::new();
    let mut planTier = tier;

    if let Some(byId) = resp["rateLimitsByLimitId"].as_object() {
        for (limitId, snap) in byId {
            if planTier.is_none()
                && let Some(pt) = snap["planType"].as_str()
            {
                planTier = Some(formatPlanType(pt));
            }
            if let Some(g) = groupFromSnapshot(limitId, snap) {
                groups.push(g);
            }
        }
    }
    if groups.is_empty() {
        let primary = &resp["rateLimits"];
        if planTier.is_none()
            && let Some(pt) = primary["planType"].as_str()
        {
            planTier = Some(formatPlanType(pt));
        }
        if let Some(g) = groupFromSnapshot("Codex 额度", primary) {
            groups.push(g);
        }
    }

    let notice = if resp["ordinaryUsageAllowed"] == false {
        Some("当前额度已达上限，请等待窗口重置".to_owned())
    } else if groups.is_empty() {
        Some("当前账号未返回可用额度桶（API Key 或自定义供应商不提供订阅窗口额度）".to_owned())
    } else {
        None
    };

    AccountQuota {
        source: "acp:codex".to_owned(),
        tier: planTier,
        authMethod,
        description: None,
        notice,
        groups,
        rawLines: Vec::new(),
        fetchedAt: quotaNowMs(),
        cached: false,
    }
}

pub fn buildMcpServersConfig(entries: &[Value]) -> Option<Value> {
    if entries.is_empty() {
        return None;
    }
    let mut map = Map::new();
    for entry in entries {
        let Some(name) = entry["name"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(command) = entry["command"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let args = entry["args"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut envMap = Map::new();
        if let Some(arr) = entry["env"].as_array() {
            for item in arr {
                if let (Some(k), Some(v)) = (item["name"].as_str(), item["value"].as_str()) {
                    envMap.insert(k.to_owned(), json!(v));
                }
            }
        } else if let Some(obj) = entry["env"].as_object() {
            for (k, v) in obj {
                if let Some(s) = v.as_str() {
                    envMap.insert(k.clone(), json!(s));
                }
            }
        }
        map.insert(
            name.to_owned(),
            json!({
                "command": command,
                "args": args,
                "env": envMap,
                "tool_timeout_sec": toolTimeoutSecs,
            }),
        );
    }
    (!map.is_empty()).then_some(Value::Object(map))
}

pub fn unixSecToRfc3339(secs: i64) -> String {
    unixSecToIso(secs).unwrap_or_default()
}
