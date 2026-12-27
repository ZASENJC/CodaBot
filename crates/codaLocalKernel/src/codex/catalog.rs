//! 给 Coda 通道的 Codex 生成模型目录（官方配置项 `model_catalog_json`）：Codex 按目录决定给模型哪些工具、多大窗口、能不能看图。
//! 不给目录时，账号里的 GPT 型号会套用 Codex 自带条目（代码模式与加密的子代理消息，经模型桥用不了），
//! 其余型号只有最保守的后备条目（没有 `apply_patch`，窗口一律按默认值算）。

use super::binary::{CodexProbe, childPath, launcherFor, tomlStringLiteral};
use super::host::{CodexCodaCatalog, CodexCodaModel};
use crate::acp::process::captureCommand;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

const debugTimeout: Duration = Duration::from_secs(6);
const catalogLimit: u64 = 16 * 1024 * 1024;
pub(super) const dirName: &str = "codexModels";

/// 自带目录里能直接套用的一条，以及 Codex 认识的思考档位。
struct Template {
    entry: Value,
    efforts: BTreeSet<String>,
}

/// （版本, 模板）；版本变了重新读。
static template: parking_lot::Mutex<Option<(String, Arc<Template>)>> = parking_lot::Mutex::new(None);

/// 返回要追加的启动参数；目录写不成或 Codex 不接受时为空，Codex 照旧按后备条目工作。阻塞执行。
/// `tools` 为真时另开任务清单与默认模式下的提问（Bot 单聊没有对应界面，不开）。
pub(super) fn launchArgs(probe: &CodexProbe, dir: &Path, catalog: &CodexCodaCatalog, tools: bool) -> Vec<String> {
    let found = {
        let mut cached = template.lock();
        match cached.as_ref().filter(|(version, _)| *version == probe.version) {
            Some((_, found)) => Some(found.clone()),
            None => {
                let found = readTemplate(probe).map(Arc::new);
                // 没读成的不记，下次启动再试。
                *cached = found.clone().map(|found| (probe.version.clone(), found));
                found
            }
        }
    };
    let Some(found) = found.filter(|_| !catalog.models.is_empty()) else { return Vec::new() };
    let models: Vec<Value> = catalog.models.iter().enumerate().map(|(at, model)| entry(&found, model, at)).collect();
    let body = json!({ "models": models }).to_string();
    let mut hasher = DefaultHasher::new();
    body.hash(&mut hasher);
    let file = dir.join(dirName).join(format!("{:016x}.json", hasher.finish()));

    let mut args = vec!["-c".to_owned(), format!("model_catalog_json={}", tomlStringLiteral(&file.to_string_lossy()))];
    if tools {
        for option in [
            "tools.update_plan={enabled=true}",
            "features.default_mode_request_user_input=true",
            "suppress_unstable_features_warning=true",
        ] {
            args.extend(["-c".to_owned(), option.to_owned()]);
        }
    }
    // 中枢启动时清空这个目录，文件还在就是这次运行里已经验证过的。
    if file.is_file() {
        return args;
    }
    let written = std::fs::create_dir_all(dir.join(dirName)).and_then(|()| std::fs::write(&file, body));
    if let Err(error) = written {
        tracing::warn!(%error, "Codex 模型目录没有写成");
        return Vec::new();
    }
    // 配置有误时 Codex 会直接起不来，先让它自己读一遍。
    if debugModels(probe, &args).is_none() {
        tracing::warn!(version = %probe.version, "Codex 不接受生成的模型目录，改用后备条目");
        let _ = std::fs::remove_file(&file);
        return Vec::new();
    }
    args
}

fn debugModels(probe: &CodexProbe, extra: &[String]) -> Option<Value> {
    let launcher = launcherFor(&probe.binary).ok()?;
    let mut args: Vec<&str> = launcher.leadArgs.iter().map(String::as_str).collect();
    args.extend(["debug", "models"]);
    if extra.is_empty() {
        args.push("--bundled");
    }
    args.extend(extra.iter().map(String::as_str));
    let env = [("PATH".to_owned(), childPath(probe.binary.parent()))];
    let out = captureCommand(&launcher.program, &args, &env, debugTimeout, catalogLimit).ok()?;
    out.success.then(|| serde_json::from_str(&out.stdout).ok()).flatten()
}

fn readTemplate(probe: &CodexProbe) -> Option<Template> {
    let bundled = debugModels(probe, &[])?;
    let models = bundled["models"].as_array()?;
    let patches = |model: &&Value| model["apply_patch_tool_type"].is_string();
    let plain = |model: &&Value| {
        patches(model) && model["tool_mode"].is_null() && model["multi_agent_version"].is_null() && model["use_responses_lite"] != true
    };
    let entry = models.iter().find(plain).or_else(|| models.iter().find(patches))?.clone();
    let efforts = models
        .iter()
        .flat_map(|model| model["supported_reasoning_levels"].as_array().into_iter().flatten())
        .filter_map(|level| level["effort"].as_str().map(str::to_owned))
        .chain(["none", "minimal", "low", "medium", "high", "xhigh"].map(str::to_owned))
        .collect();
    Some(Template { entry, efforts })
}

fn entry(found: &Template, model: &CodexCodaModel, at: usize) -> Value {
    let mut out = found.entry.clone();
    let Some(fields) = out.as_object_mut() else { return Value::Null };
    // 代码模式与新版子代理要求模型服务解密内容；升级与上新提示只对 OpenAI 账号有意义。
    for key in ["tool_mode", "multi_agent_version"] {
        fields.remove(key);
    }
    for key in ["comp_hash", "model_messages", "upgrade", "availability_nux"] {
        fields.insert(key.to_owned(), Value::Null);
    }
    let efforts: Vec<Value> = model
        .reasoningLevels
        .iter()
        .map(|(id, name)| (if id == "off" { "none" } else { id.as_str() }, name))
        .filter(|(id, _)| found.efforts.contains(*id))
        .map(|(id, name)| json!({ "effort": id, "description": name }))
        .collect();
    let default = model.defaultReasoning.as_deref().filter(|id| efforts.iter().any(|level| level["effort"] == **id));
    let default = default.map(str::to_owned).or_else(|| efforts.first().and_then(|level| level["effort"].as_str().map(str::to_owned)));
    // 官方说明开头写明模型身份，这里的模型不一定是它。
    let instructions = fields.get("base_instructions").and_then(Value::as_str).unwrap_or_default();
    let instructions = instructions.replacen(" based on GPT-5.", ".", 1);
    let set = [
        ("slug", json!(model.id)),
        ("display_name", json!(model.name)),
        ("description", json!(model.description)),
        ("priority", json!(at)),
        ("visibility", json!("list")),
        ("supported_in_api", json!(true)),
        ("supported_reasoning_levels", json!(efforts)),
        ("default_reasoning_level", json!(default)),
        ("context_window", json!(model.contextWindow)),
        ("max_context_window", json!(model.contextWindow)),
        ("input_modalities", if model.vision { json!(["text", "image"]) } else { json!(["text"]) }),
        ("supports_image_detail_original", json!(false)),
        ("support_verbosity", json!(false)),
        ("supports_search_tool", json!(false)),
        ("use_responses_lite", json!(false)),
        ("additional_speed_tiers", json!([])),
        ("service_tiers", json!([])),
        ("base_instructions", json!(instructions)),
    ];
    for (key, value) in set {
        fields.insert(key.to_owned(), value);
    }
    out
}
