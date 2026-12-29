//! 主人管理的 Coda 规则。对话工具模式与内核原生权限各自生效。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{
    desktop::DesktopHost,
    policy::{PermissionMode, ReviewDecision},
    settings::{SettingsStore, StoreError},
};
use coda_contracts::{ClientPermissionEvent, ClientPermissionRule, ClientPermissions};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::VecDeque;

const rulesKey: &str = "permissionRules";
const recentLimit: usize = 100;
static recentEvents: Mutex<VecDeque<ClientPermissionEvent>> = Mutex::new(VecDeque::new());

/// 只在当前客户端进程内保留判定元数据。外部内核的标题与参数都可能含私人内容。
pub(crate) fn record(source: &str, tool: &str, result: &str, basis: &str) {
    let mut rows = recentEvents.lock();
    rows.push_front(ClientPermissionEvent {
        time: chrono::Utc::now().to_rfc3339(),
        source: source.to_owned(),
        tool: if matches!(tool, "原生工具" | "内核工具") || validName(tool) {
            tool
        } else {
            "扩展工具"
        }
        .to_owned(),
        result: result.to_owned(),
        basis: basis.to_owned(),
    });
    rows.truncate(recentLimit);
}

#[cfg(feature = "localKernel")]
pub(crate) fn nativeResult(
    id: Option<&str>,
    options: &[coda_local_kernel::acp::api::AcpPermissionOption],
) -> &'static str {
    match options.iter().find(|o| Some(o.optionId.as_str()) == id) {
        Some(option) if option.kind.starts_with("allow") => "允许",
        Some(option) if option.kind.starts_with("reject") => "拒绝",
        _ => "取消",
    }
}

fn validName(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 96
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

#[derive(Default)]
pub struct Rules(Vec<ClientPermissionRule>);

impl Rules {
    pub(crate) fn read(value: Option<&Value>) -> anyhow::Result<Self> {
        Ok(Self(
            value
                .map(|v| serde_json::from_value(v.clone()))
                .transpose()?
                .unwrap_or_default(),
        ))
    }

    fn find(&self, kind: &str, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|row| row.kind == kind && row.key == key)
            .map(|row| row.value.as_str())
    }

    /// 专用工具包直接走自身的主人授权卡，限制规则与普通回合取自同一份配置。
    pub(crate) fn requiresCard(conf: &Value, name: &str) -> Result<bool, String> {
        let rules = Self::read(conf.get(rulesKey)).map_err(|_| "读取权限规则失败")?;
        match rules.find("tool", name) {
            None => Ok(false),
            Some("ask") => Ok(true),
            _ => Err("权限管理已禁止该工具".to_owned()),
        }
    }

    #[cfg(any(feature = "work", feature = "harness"))]
    pub(crate) fn toolkitCard(data: &std::path::Path, name: &str) -> Result<bool, String> {
        let conf = crate::settings::readJson(data, "settings.json").map_err(|_| "读取权限配置失败")?;
        Self::requiresCard(&conf, name)
    }

    pub(crate) fn mode(&self, file: Option<&str>, default: PermissionMode) -> PermissionMode {
        match file.and_then(|id| self.find("bot", id)) {
            Some("auto") => PermissionMode::Auto,
            Some("ask") => PermissionMode::Ask,
            Some("full") => PermissionMode::Full,
            _ => default,
        }
    }

    pub(crate) fn restrict(&self, tool: &str, decision: ReviewDecision) -> ReviewDecision {
        if matches!(decision, ReviewDecision::Blocked { .. }) {
            return decision;
        }
        match self.find("tool", tool) {
            Some("deny") => ReviewDecision::Blocked {
                reason: "已在权限管理中禁止".into(),
            },
            Some("ask") if !matches!(decision, ReviewDecision::RequireConfirmation { .. }) => {
                ReviewDecision::RequireConfirmation {
                    reason: "已设为逐次确认".into(),
                }
            }
            _ => decision,
        }
    }
}

pub(crate) fn manage(
    store: &SettingsStore,
    host: &DesktopHost,
    change: Option<Value>,
) -> Result<Value, StoreError> {
    let read = |v: Option<&Value>| Rules::read(v).map_err(|_| StoreError::bad("权限规则无效"));
    let rules = if let Some(value) = change {
        let row: ClientPermissionRule =
            serde_json::from_value(value).map_err(|_| StoreError::bad("权限参数无效"))?;
        let valid = match row.kind.as_str() {
            "tool" => {
                validName(&row.key) && matches!(row.value.as_str(), "inherit" | "ask" | "deny")
            }
            "bot" => {
                matches!(row.value.as_str(), "inherit" | "ask" | "auto" | "full")
                    && crate::bot::registry::isValidBotFile(&row.key)
                    && (row.value == "inherit"
                        || host
                            .botRegistry()
                            .read()
                            .map_err(|_| StoreError::bad("读取角色列表失败"))?
                            .bots
                            .get(&row.key)
                            .is_some_and(|meta| meta.members.is_none()))
            }
            _ => false,
        };
        if !valid {
            return Err(StoreError::bad("权限规则或角色无效"));
        }
        store.update(|map| {
            let mut rules = read(map.get(rulesKey))?.0;
            rules.retain(|item| item.kind != row.kind || item.key != row.key);
            if row.value != "inherit" {
                rules.push(row);
            }
            if rules.len() > 1024 {
                return Err(StoreError::bad("权限规则已达上限"));
            }
            map.insert(rulesKey.to_owned(), json!(rules));
            Ok(rules)
        })?
    } else {
        read(store.read()?.get(rulesKey))?.0
    };
    let history = recentEvents.lock().iter().cloned().collect();
    Ok(json!(ClientPermissions { rules, history }))
}
