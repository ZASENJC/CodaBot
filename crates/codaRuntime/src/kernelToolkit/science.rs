//! 论文工具包：注入 Science 单聊的 `coda-science`（科研工具）、`coda-memory`（论文工作区记忆）与 `coda-browser`（受控浏览器）。
//! 工具清单固定，执行交给该会话进行中的研讨回合（[`TurnTools`]），审查、授权卡、回合护栏与脱敏都在那里。
//! 没有进行中的回合时一律拒绝，内核不能在主人没发消息时自己动论文工作区。
use super::{
    grants::{Grant, Grants},
    memory::memoryTool,
};
use crate::{
    browserProtocol::{browserPrompt, browserTool},
    desktop::DesktopHost,
    mcpServer::{
        CallContext, SourceFuture, ToolSource,
        access::{GrantAdmission, GrantAuthority},
        toMcpCallToolResult,
    },
    memory::{MemoryContext, parseSettingsConfig},
};
use async_trait::async_trait;
use coda_contracts::KernelToolResult;
use coda_science::tools::{ToolCatalogMode, scienceToolDescriptorsForMode};
use parking_lot::Mutex;
use rmcp::{
    ErrorData,
    model::{
        CallToolResult, ContentBlock, JsonObject, ListResourcesResult, ListToolsResult, ReadResourceResult, Tool,
    },
};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{Arc, Weak},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub(crate) const tokenPrefix: &str = "coda_sci_";
const tokenEnv: &str = "CODA_SCIENCE_TOKEN";

const guide: &str = "论文工作区的工具。检索与导入文献用 literatureSearch、scienceKnowledge，读写文稿用 scienceManuscript：改动一律经 proposeEdit 提交修改建议，由研究者审阅后才生效，不要直接改写文稿文件。科研绘图用 runScienceFigure，会留下脚本、数据与版本记录，不要另起脚本出图。";
const browserGuide: &str = "本机受控浏览器。需要浏览网页、查找文献线索或核对出版信息时使用。它不下载文件，找到论文后改用 DOI 或 arXiv 编号经 coda-science 的 scienceKnowledge（importPaper）导入工作区。";

/// 研讨回合的工具执行入口。
#[async_trait]
pub(crate) trait TurnTools: Send + Sync {
    async fn call(&self, name: String, args: JsonObject, cancel: &CancellationToken) -> anyhow::Result<KernelToolResult>;
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Service {
    Science,
    Memory,
    Browser,
}

impl Service {
    fn name(self) -> &'static str {
        match self {
            Self::Science => "coda-science",
            Self::Memory => "coda-memory",
            Self::Browser => "coda-browser",
        }
    }
}

struct Session {
    owner: Uuid,
    service: Service,
    delegation: &'static str,
}

/// 登记序号与本轮工具：序号用来分辨是不是同一轮，旧回合收尾时不会误删新回合。
type Turn = (u64, Arc<dyn TurnTools>);

pub(crate) struct ScienceToolkit {
    host: Weak<DesktopHost>,
    port: Box<dyn Fn() -> Option<u16> + Send + Sync>,
    browser: Box<dyn Fn() -> bool + Send + Sync>,
    grants: Grants<Session>,
    turns: Mutex<HashMap<Uuid, Turn>>,
    me: Weak<Self>,
}

impl ScienceToolkit {
    pub(crate) fn new(
        host: Weak<DesktopHost>,
        port: impl Fn() -> Option<u16> + Send + Sync + 'static,
        browser: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            host,
            port: Box::new(port),
            browser: Box::new(browser),
            grants: Grants::new(tokenPrefix, tokenEnv),
            turns: Mutex::default(),
            me: me.clone(),
        })
    }

    /// 返回本会话三个服务的授权 ID 与注入条目。论文工具签发不了时整组不注入。
    pub(super) fn issue(
        &self,
        owner: Uuid,
        native: Option<&'static str>,
    ) -> Option<(Vec<String>, Vec<Value>)> {
        let host = self.host.upgrade()?;
        let delegation = crate::builtinTools::browserGuide(&host, native);
        let port = (self.port)()?;
        let mut ids = Vec::new();
        let mut entries = Vec::new();
        for service in [Service::Science, Service::Memory, Service::Browser] {
            let Some((id, entry)) = self.grants.issue(service.name(), port, Session { owner, service, delegation }) else {
                ids.iter().for_each(|id: &String| self.grants.revoke(id));
                return None;
            };
            ids.push(id);
            entries.push(entry);
        }
        Some((ids, entries))
    }

    pub(super) fn revoke(&self, id: &str) {
        self.grants.revoke(id);
    }

    pub(crate) fn shutdown(&self) {
        self.grants.clear();
        self.turns.lock().clear();
    }

    /// 登记进行中的研讨回合，返回值释放后工具随即停用。
    pub(crate) fn begin(&self, owner: Uuid, tools: Arc<dyn TurnTools>) -> ActiveTurn {
        static next: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.turns.lock().insert(owner, (id, tools));
        ActiveTurn {
            toolkit: self.me.clone(),
            owner,
            id,
        }
    }

    fn active(&self, owner: Uuid) -> Option<Arc<dyn TurnTools>> {
        self.turns.lock().get(&owner).map(|(_, tools)| tools.clone())
    }

    fn tools(&self, scope: &Session) -> Vec<Tool> {
        match scope.service {
            Service::Science => scienceTools(),
            Service::Memory => self
                .host
                .upgrade()
                .and_then(|host| host.settings().ok())
                .filter(|conf| parseSettingsConfig(conf).enabled)
                .and_then(|_| memoryTool(&MemoryContext::forScienceWorkspace("", Path::new(""))))
                .into_iter()
                .collect(),
            Service::Browser if (self.browser)() => vec![browserTool(scope.delegation)],
            Service::Browser => Vec::new(),
        }
    }
}

/// 研讨回合可用的全部工具名，审查宿主据此认领。
pub(crate) fn toolNames() -> HashSet<String> {
    scienceTools()
        .into_iter()
        .map(|tool| tool.name.into_owned())
        .chain(["memory".to_owned(), "browser".to_owned()])
        .collect()
}

fn scienceTools() -> Vec<Tool> {
    scienceToolDescriptorsForMode(ToolCatalogMode::ScienceWorkspace)
        .into_iter()
        .filter_map(|desc| {
            let Ok(Value::Object(schema)) = serde_json::to_value(&desc.parameters) else {
                return None;
            };
            Some(Tool::new(desc.name.to_string(), desc.description, Arc::new(schema)))
        })
        .collect()
}

/// 进行中的研讨回合登记，释放时只撤下自己那份。
pub(crate) struct ActiveTurn {
    toolkit: Weak<ScienceToolkit>,
    owner: Uuid,
    id: u64,
}

impl Drop for ActiveTurn {
    fn drop(&mut self) {
        let Some(toolkit) = self.toolkit.upgrade() else {
            return;
        };
        let mut turns = toolkit.turns.lock();
        if turns.get(&self.owner).is_some_and(|(id, _)| *id == self.id) {
            turns.remove(&self.owner);
        }
    }
}

impl GrantAuthority for ScienceToolkit {
    fn admit(&self, token: &str) -> Option<GrantAdmission> {
        let grant = self.grants.resolve(token)?;
        Some(GrantAdmission {
            grantId: grant.id.clone(),
            revoked: grant.revoked.clone(),
            source: Arc::new(ScienceSource {
                toolkit: self.me.upgrade()?,
                grant,
            }),
        })
    }
}

struct ScienceSource {
    toolkit: Arc<ScienceToolkit>,
    grant: Arc<Grant<Session>>,
}

impl ToolSource for ScienceSource {
    fn instructions(&self) -> Option<String> {
        match self.grant.scope.service {
            Service::Science => Some(guide.to_owned()),
            Service::Memory => None,
            Service::Browser => Some(format!("{browserGuide}\n\n{}\n\n{browserPrompt}", self.grant.scope.delegation)),
        }
    }

    fn listTools(&self, _: CallContext) -> SourceFuture<'_, ListToolsResult> {
        Box::pin(async move {
            Ok(ListToolsResult {
                tools: self.toolkit.tools(&self.grant.scope),
                ..Default::default()
            })
        })
    }

    fn callTool(&self, name: String, arguments: JsonObject, context: CallContext) -> SourceFuture<'_, CallToolResult> {
        Box::pin(async move {
            let Session { owner, .. } = self.grant.scope;
            if !self.toolkit.tools(&self.grant.scope).iter().any(|tool| tool.name == name) {
                return Err(ErrorData::invalid_params(
                    format!("工具不存在或不在本次授权内：{name}"),
                    None,
                ));
            }
            let failed = |text: String| CallToolResult::error(vec![ContentBlock::text(text)]);
            let Some(turn) = self.toolkit.active(owner) else {
                return Ok(failed("当前没有进行中的研讨回合，不能使用论文工作区的工具".to_owned()));
            };
            // 内核放弃这次调用时本函数会被直接丢弃。操作随之取消，但要由单独的任务收尾，页面上的授权卡和工具状态才会结束。
            let cancel = self.grant.revoked.child_token();
            let _guard = cancel.clone().drop_guard();
            let call = tokio::spawn(async move { turn.call(name, arguments, &cancel).await });
            let result = tokio::select! {
                biased;
                _ = context.ended.cancelled() => return Ok(failed("会话已结束".to_owned())),
                result = call => result.unwrap_or_else(|error| Err(error.into())),
            };
            Ok(match result.and_then(|value| Ok(serde_json::to_value(value)?)) {
                Ok(value) => toMcpCallToolResult(value),
                Err(error) => failed(error.to_string()),
            })
        })
    }

    fn listResources(&self, _: CallContext) -> SourceFuture<'_, ListResourcesResult> {
        Box::pin(async { Ok(ListResourcesResult::default()) })
    }

    fn readResource(&self, uri: String, _: CallContext) -> SourceFuture<'_, ReadResourceResult> {
        Box::pin(async move { Err(ErrorData::resource_not_found(format!("资源不存在：{uri}"), None)) })
    }
}
