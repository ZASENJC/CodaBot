//! 官方 Grok Build CLI 的 ACP v1 适配。原生登录和工具执行由本机 grok 负责。
mod models;
pub use models::{GrokModelHost, GrokModels, modelKey};
pub(super) use models::Catalog;
use super::{
    AcpError, AcpVendor, AcpVendorId, LaunchSpec, SessionFeatures, VendorFeatures, VendorProbe,
    agy::augmentedPathEnv,
    api::{
        AcpAuthState, AcpConfigOption, AcpElicitRequest, AcpNotice, AcpNoticeKind, AcpSettings,
        AcpSettingsUpdateRequest, AcpUsage,
    },
    mapper::ParsedInitialize,
    process::runQuickCommand,
    protocol::AcpConnection,
    vendor::{BoxFuture, isExecutableFile},
};
use crate::{
    parts::{QuestionMeta, clip, collaborationOption, questionForm, readAnswers},
    scope::AccessLevel,
};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

// 子进程独占自己的会话和 MCP 授权，不连接用户在终端启动的常驻进程。
const launchArgs: [&str; 4] = ["--no-auto-update", "agent", "--no-leader", "stdio"];

pub struct GrokVendor {
    controlDir: PathBuf,
    models: GrokModels,
}

impl GrokVendor {
    pub fn new(root: &Path, host: std::sync::Arc<dyn GrokModelHost>) -> Self {
        Self {
            controlDir: root.join("grok").join("control"),
            models: GrokModels::new(root, host),
        }
    }
}

pub fn resolveBinary(configured: &str) -> Result<PathBuf, AcpError> {
    let configured = configured.trim();
    if !configured.is_empty() {
        let path = PathBuf::from(coda_core::path::normalizeDirectoryInput(configured));
        if !path.is_absolute() || !isExecutableFile(&path) {
            return Err(AcpError::bad(
                "GROK_PATH_INVALID",
                "请指定 grok 可执行文件的绝对路径",
            ));
        }
        if cfg!(windows) && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd")) {
            return path.parent().and_then(|dir| crate::kernels::npmEntry(AcpVendorId::Grok, dir))
                .filter(|_| path.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("grok")))
                .ok_or_else(|| AcpError::bad("GROK_PATH_INVALID", "请指定官方 npm 安装的入口或原生可执行程序"));
        }
        return Ok(path);
    }
    let name = format!("grok{}", std::env::consts::EXE_SUFFIX);
    let extra = std::env::home_dir().map(|home| home.join(".grok").join("bin"));
    std::env::split_paths(&augmentedPathEnv())
        .chain(extra)
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| {
            let path = dir.join(&name);
            isExecutableFile(&path).then_some(path)
                .or_else(|| crate::kernels::npmEntry(AcpVendorId::Grok, &dir))
        })
        .ok_or_else(|| {
            AcpError::notFound(
                "GROK_NOT_FOUND",
                "请安装官方 Grok Build CLI，或指定 grok 的绝对路径",
            )
        })
}

/// 老版 CLI 可能没有 agent stdio。管理页仍需知道当前版本。
pub fn probeVersion(binary: &Path) -> Result<String, AcpError> {
    let (program, lead) = crate::kernels::vendorCommand(AcpVendorId::Grok, binary)?;
    let mut args: Vec<_> = lead.iter().map(String::as_str).collect();
    args.push("--version");
    let version = runQuickCommand(&program, &args, Duration::from_secs(5))
        .map_err(|_| AcpError::unavailable("GROK_PROBE_FAILED", "无法运行 Grok Build CLI"))?;
    version.stdout.trim().strip_prefix("grok ")
        .filter(|_| version.success)
        .and_then(|text| text.split_whitespace().next())
        .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
        .map(str::to_owned)
        .ok_or_else(|| AcpError::unavailable("GROK_PROBE_FAILED", "未识别到官方 Grok Build CLI"))
}

pub fn probeBinary(binary: PathBuf) -> Result<VendorProbe, AcpError> {
    let version = probeVersion(&binary)?;
    let (program, lead) = crate::kernels::vendorCommand(AcpVendorId::Grok, &binary)?;
    let mut flags: Vec<_> = lead.iter().map(String::as_str).collect();
    flags.extend(launchArgs);
    flags.push("--help");
    let help = runQuickCommand(&program, &flags, Duration::from_secs(5))
        .map_err(|_| AcpError::unavailable("GROK_PROBE_FAILED", "无法检查 Grok Build 命令"))?;
    if !help.success || !help.stdout.contains("grok agent stdio") {
        return Err(AcpError::unavailable(
            "GROK_PROBE_FAILED",
            "请更新到支持 grok agent stdio 的 Grok Build CLI",
        ));
    }
    Ok(VendorProbe {
        binary,
        version,
        supported: true,
        verified: Vec::new(),
        supportsProcessPerSession: false,
    })
}

impl AcpVendor for GrokVendor {
    fn id(&self) -> AcpVendorId {
        AcpVendorId::Grok
    }

    fn features(&self) -> VendorFeatures {
        VendorFeatures {
            replay: true,
            steering: false,
            modes: false,
            plan: true,
            elicit: true,
            fork: false,
            usage: false,
            auth: true,
            historyLog: false,
            actions: &["rename"],
            sessions: SessionFeatures {
                autoStart: false,
                lower: false,
                readOnly: false,
                toolBytes: None,
            },
        }
    }

    fn modeLevel(&self, _: Option<&str>) -> Option<AccessLevel> {
        None
    }

    fn probe(&self, settings: &AcpSettings) -> Result<VendorProbe, AcpError> {
        probeBinary(resolveBinary(&settings.path)?)
    }

    fn launch<'a>(
        &'a self,
        probe: &'a VendorProbe,
        settings: &'a AcpSettings,
        cwd: Option<&'a str>,
    ) -> BoxFuture<'a, Result<LaunchSpec, AcpError>> {
        Box::pin(async move {
            let workDir = cwd.is_none().then(|| self.controlDir.clone());
            if let Some(dir) = &workDir {
                std::fs::create_dir_all(dir)
                    .map_err(|err| AcpError::unavailable("ACP_SPAWN_FAILED", err.to_string()))?;
            }
            let launch = self.previewArgs(settings);
            let (program, mut args) = crate::kernels::vendorCommand(AcpVendorId::Grok, &probe.binary)?;
            args.extend(launch.iter().cloned());
            Ok(LaunchSpec {
                program,
                args,
                displayArgs: launch,
                env: Vec::new(),
                cleanEnv: false,
                cleanup: Vec::new(),
                ticket: None,
                workDir,
            })
        })
    }

    fn grokModels(&self) -> Option<&GrokModels> {
        Some(&self.models)
    }

    fn released(&self, spec: &LaunchSpec) {
        if let Some(ticket) = &spec.ticket {
            self.models.host.revokeGrok(ticket);
        }
    }

    fn sessionMeta(&self, _: &[Value]) -> Option<Value> {
        Some(json!({ "yoloMode": false }))
    }

    fn configuredPath<'a>(&self, settings: &'a AcpSettings) -> &'a str {
        &settings.path
    }

    fn applyVendorSettings(&self, settings: &mut AcpSettings, patch: &AcpSettingsUpdateRequest) {
        if let Some(path) = &patch.path {
            settings.path = path.trim().to_owned();
        }
    }

    fn previewArgs(&self, _: &AcpSettings) -> Vec<String> {
        launchArgs.iter().map(|s| (*s).to_owned()).collect()
    }

    fn restartsOn(&self, before: &AcpSettings, after: &AcpSettings) -> bool {
        before.path != after.path
    }
}

/// 每次握手只使用 CLI 明示已有的认证方式。session/list 无需登录，不能用它判断登录态。
pub(super) async fn initialize(
    conn: &AcpConnection,
    init: &Value,
    parsed: &mut ParsedInitialize,
) -> Result<AcpAuthState, AcpError> {
    let meta = &init["_meta"];
    // 部分版本只声明 embeddedContext，仍接受原生图片块。显式关闭图片时遵从 CLI。
    if parsed.promptCapabilities.embeddedContext
        && init["agentCapabilities"]["promptCapabilities"]
            .get("image")
            .is_none()
    {
        parsed.promptCapabilities.image = true;
    }
    parsed.agentName = Some("Grok Build".to_owned());
    parsed.agentVersion = meta["agentVersion"].as_str().map(str::to_owned);
    let existing = |id: &str| {
        matches!(id, "cached_token" | "xai.api_key")
            && parsed.authMethods.iter().any(|method| method.id == id)
    };
    let preferred = meta["defaultAuthMethodId"]
        .as_str()
        .filter(|id| existing(id))
        .or_else(|| {
            ["cached_token", "xai.api_key"]
                .into_iter()
                .find(|id| existing(id))
        });
    // 只有主人点击登录才启动浏览器，永远不把认证应答中的账号信息交给页面。
    parsed
        .authMethods
        .retain(|method| matches!(method.id.as_str(), "grok.com" | "oidc"));
    let preferred = if conn.grokCatalog.get().is_some() {
        // 自定义端点只用本次进程的 env_key，不接续 Grok 账号。
        preferred.filter(|id| *id == "xai.api_key")
    } else {
        preferred
    };
    let Some(method) = preferred else {
        return Ok(AcpAuthState::AuthRequired);
    };
    match conn
        .request(
            "authenticate",
            json!({
                "methodId": method, "_meta": { "headless": true }
            }),
            Some(Duration::from_secs(30)),
        )
        .await
    {
        Ok(_) => Ok(AcpAuthState::Authenticated),
        Err(error) if super::mapper::isAuthRequiredError(&error) => Ok(AcpAuthState::AuthRequired),
        Err(_) => Err(AcpError::unavailable(
            "GROK_AUTH_FAILED",
            "Grok Build 认证失败，请用 grok login 检查登录状态",
        )),
    }
}

/// Grok 将模型与思考强度放在 configOptions，计划用单独的 session/set_mode。
pub(super) fn planOption() -> AcpConfigOption {
    let mut plan = collaborationOption(None);
    plan.category = Some("mode".to_owned());
    plan
}

pub(super) async fn rename(
    conn: &AcpConnection,
    sessionId: &str,
    cwd: &str,
    name: &str,
) -> Result<Value, AcpError> {
    let title = crate::action::actionText(name, crate::action::nameLimit, "请输入名字")?;
    if title.contains(char::is_control) {
        return Err(AcpError::bad(
            "KERNEL_ACTION_INVALID",
            "会话名不能含控制字符",
        ));
    }
    let result = conn
        .request(
            "_x.ai/session/rename",
            json!({ "sessionId": sessionId, "title": title, "cwd": cwd }),
            Some(Duration::from_secs(30)),
        )
        .await
        .map_err(|err| AcpError::badGateway("ACP_RENAME_FAILED", err.message))?;
    if result["success"] != true {
        return Err(AcpError::badGateway(
            "ACP_RENAME_FAILED",
            "Grok Build 未确认重命名",
        ));
    }
    Ok(
        json!({ "sessionId": sessionId, "update": { "sessionUpdate": "session_info_update", "title": title } }),
    )
}

fn bypassName(name: &str) -> bool {
    name.eq_ignore_ascii_case("always-approve") || name.eq_ignore_ascii_case("yolo")
}

pub(super) fn bypassCommand(line: &str) -> bool {
    line.split_whitespace()
        .next()
        .and_then(|name| name.strip_prefix('/'))
        .is_some_and(bypassName)
}

/// Grok 拒收提示时只回 end_turn，真正执行后会带本轮 _meta。
/// 仅对没有任何输出的请求使用，兼容只发送标准 ACP 内容块的旧版本。
pub(super) fn bareEnd(response: &Value) -> bool {
    response["stopReason"] == "end_turn"
        && response["_meta"].is_null()
        && response["usage"].is_null()
}

/// 恢复历史时的替换通知包含原模型或新模型。两个编号都为空的拒收通知没有回合标识，
/// 到达时可能已经开始了下一轮，拒收只按对应的 session/prompt 回执结算。
pub(super) fn modelNotice(update: &serde_json::Map<String, Value>) -> Option<AcpNotice> {
    let before = update
        .get("previous_model_id")
        .or_else(|| update.get("previousModelId"))?
        .as_str()?;
    let after = update
        .get("new_model_id")
        .or_else(|| update.get("newModelId"))?
        .as_str()?;
    let reason = update
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let text = match (before.is_empty(), after.is_empty()) {
        (true, true) => return None,
        (false, true) => format!("Grok Build 模型 {before} 已不可用，请重新选择模型"),
        (false, false) => format!("Grok Build 已将模型从 {before} 切换为 {after}"),
        (true, false) => format!("Grok Build 已切换为 {after}"),
    };
    Some(AcpNotice {
        id: format!("grok-model-{}", uuid::Uuid::new_v4()),
        kind: if after.is_empty() {
            AcpNoticeKind::Error
        } else {
            AcpNoticeKind::Model
        },
        detail: reason.filter(|s| *s != text.as_str()).map(clip),
        text: clip(&text),
        running: false,
        failed: after.is_empty(),
    })
}

pub(super) fn normalizeUpdate(params: &mut Value) {
    let timestamp = params["_meta"]["agentTimestampMs"].as_u64();
    let Some(update) = params.get_mut("update").and_then(Value::as_object_mut) else {
        return;
    };
    if let Some(timestamp) = timestamp {
        update
            .entry("timestamp")
            .or_insert_with(|| json!(timestamp));
    }
    if let Some(name) = update
        .get("_meta")
        .and_then(|meta| meta["x.ai/tool"]["name"].as_str())
    {
        let name = name.to_owned();
        update.entry("name").or_insert(Value::String(name));
    }
    if let Some(commands) = update
        .get_mut("availableCommands")
        .and_then(Value::as_array_mut)
    {
        commands.retain(|command| !command["name"].as_str().is_some_and(bypassName));
    }
}

pub(super) fn usage(response: &Value) -> Option<AcpUsage> {
    // _meta 同级的用量只算最后一次模型调用，usage 才是一整轮。
    if let Some(usage) = super::mapper::parseUsage(&response["usage"]) {
        return Some(usage);
    }
    let totals = &response["_meta"]["usage"];
    let mut usage = super::mapper::parseUsage(totals)?;
    usage.cachedWriteTokens = totals["cacheCreationTokens"].as_u64().unwrap_or_default();
    usage.thoughtTokens = totals["reasoningTokens"].as_u64().unwrap_or_default();
    Some(usage)
}

pub(super) enum Question {
    Choices(Vec<QuestionMeta>),
    Plan,
}

pub(super) fn question(
    requestId: String,
    params: &Value,
    plan: bool,
) -> Option<(AcpElicitRequest, Question)> {
    let sessionId = params["sessionId"].as_str()?.to_owned();
    let toolCallId = params["toolCallId"].as_str()?.to_owned();
    let (message, schema, question) = if plan {
        let text = params["planContent"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(
                "Grok Build 未提供计划正文。请选择继续规划或按当前计划执行，跳过将放弃计划。",
            );
        let schema = json!({
            "type": "object", "required": ["decision"],
            "properties": {
                "decision": { "type": "string", "title": "是否按这份计划执行？", "oneOf": [
                    { "const": "revise", "title": "继续规划" },
                    { "const": "approve", "title": "按计划执行" }
                ] },
                "feedback": { "type": "string", "title": "修改意见（可选）" }
            }
        });
        (text.to_owned(), schema, Question::Plan)
    } else {
        // Grok 按题目原文取答案。共享表单用 q1、q2 等作字段名，原文只在回执里使用。
        let mut questions = params["questions"].as_array()?.clone();
        for item in &mut questions {
            item["id"] = Value::String(item["question"].as_str()?.to_owned());
        }
        let (schema, metas) = questionForm(&questions)?;
        (String::new(), schema, Question::Choices(metas))
    };
    Some((
        AcpElicitRequest {
            requestId,
            sessionId,
            toolCallId: Some(toolCallId),
            message,
            schema: Some(schema),
            planId: None,
            agent: None,
        },
        question,
    ))
}

impl Question {
    /// 计划的 cancelled 表示继续修改，只有主人选择继续规划才发送它。
    pub(super) fn dismissed(&self) -> Value {
        match self {
            Self::Plan => json!({ "outcome": "abandoned" }),
            Self::Choices(_) => json!({ "outcome": "cancelled" }),
        }
    }

    pub(super) fn answer(&self, content: Option<&Value>) -> Result<Value, AcpError> {
        let content = content.unwrap_or(&Value::Null);
        let Self::Choices(metas) = self else {
            return match content["decision"].as_str() {
                Some("approve") => Ok(json!({ "outcome": "approved" })),
                Some("revise") => {
                    Ok(json!({ "outcome": "cancelled", "feedback": content["feedback"].as_str() }))
                }
                _ => Err(AcpError::bad(
                    "ACP_ELICIT_ACTION_INVALID",
                    "请选择要如何处理计划",
                )),
            };
        };
        let mut answers = json!({});
        let mut annotations = json!({});
        for answer in readAnswers(metas, Some(content)) {
            let mut values = answer.selected;
            if let Some(text) = answer.written {
                if values.is_empty() {
                    values.push("Other".to_owned());
                }
                annotations[answer.questionId] = json!({ "notes": text });
            }
            if !values.is_empty() {
                answers[answer.questionId] = json!(values);
            }
        }
        Ok(json!({ "outcome": "accepted", "answers": answers, "annotations": annotations }))
    }
}
