//! 本机 Codex 模型桥宿主接口：供 `crates/codaLocalKernel/src/codex/` 向 `coda-runtime` 登记本机模型桥、
//! 吊销令牌并查询实时 Coda 模型目录（账号模型与自定义供应商模型）；`coda-local-kernel` 不反向依赖 `coda-runtime`，
//! 也不接触任何上游模型凭据。

use crate::acp::api::AcpRetry;
use coda_core::modelId::{ModelEntry, resolveModelEntry};
use serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use zeroize::Zeroizing;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// 单条可经 Coda 模型桥供 Codex 调用的模型摘要。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodexCodaModel {
    /// `"coda"`（Coda 账号模型）或 `"coda-custom"`（Coda 自定义供应商模型）。
    pub route: String,
    /// Coda 模型标识：账号模型为裸模型 ID，自定义模型为 `custom:<providerId>:<modelId>`。
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub vision: bool,
    pub contextWindow: u64,
    pub maxTokens: u64,
    /// `(档位 ID, 中文显示名)`，空表示该模型不可调节思考强度。
    pub reasoningLevels: Vec<(String, String)>,
    pub defaultReasoning: Option<String>,
    /// 以下三项只用来对回旧编号。
    pub upstream: Option<String>,
    pub group: Option<String>,
    pub isPrimary: bool,
}

/// 某工程目录下 Coda 可提供给 Codex 的模型目录与路由可用性摘要。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodexCodaCatalog {
    pub models: Vec<CodexCodaModel>,
    /// `(路由 ID, 可用模型数, 不可用原因: notLoggedIn | noProviders | unavailable)`。
    pub routes: Vec<(String, usize, Option<String>)>,
}

impl CodexCodaCatalog {
    /// 会话记着的模型现在对应哪一条：用户在站点换了默认分组后，同一条模型的编号会变。会话里留着原编号，
    /// 只在显示和查能力时对回，请求照传原编号。
    pub fn find(&self, route: &str, modelId: &str) -> Option<&CodexCodaModel> {
        resolveModelEntry(modelId, &self.models, |model| ModelEntry {
            id: &model.id,
            upstream: model.upstream.as_deref(),
            group: model.group.as_deref(),
            isPrimary: model.isPrimary,
        })
        .filter(|model| model.route == route)
    }
}

/// 为单个 `coda` 通道的 `codex app-server` 进程签发的模型桥凭据。
#[derive(Clone, Debug)]
pub struct CodexBridgeTicket {
    pub id: String,
    /// 如 `http://127.0.0.1:<port>/codex/v1`（供 Codex 拼 `/responses`）。
    pub baseUrl: String,
    /// 256 位随机运行令牌：只经进程环境变量传入，并用 `shell_environment_policy.set` 在子 shell 里置空。
    pub token: Zeroizing<String>,
    pub catalog: CodexCodaCatalog,
}

/// 模型桥代 Codex 联网搜索时，搜索项的编号都以它开头。
pub const searchItemPrefix: &str = "ws_coda_";

/// 代搜的结果，供页面显示。以 JSON 放在搜索动作 `queries` 的第二项：Codex 只显示 `query`，但会随历史保存，重开后也在。
#[derive(Default, Serialize, Deserialize)]
pub struct SearchNote {
    /// 没搜成的原因。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
    /// `(标题, 网址)`。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<(String, String)>,
}

/// 模型桥重试上游请求时的提示：（线程 ID, 第几次与原因）；次数为 0 表示已经接通。
pub type RetrySink = Arc<dyn Fn(&str, AcpRetry) + Send + Sync>;

/// 模型桥代搜之前先问：（线程 ID, 关键词）。不能搜时返回原因。
pub type SearchGate = Arc<dyn Fn(String, String) -> BoxFuture<'static, Result<(), String>> + Send + Sync>;

/// 由 `crates/codaRuntime/src/modelBridge` 实现的宿主接口。
pub trait CodexModelHost: Send + Sync {
    /// 为指定工程目录的 `coda` 通道 Codex 子进程登记模型桥并签发运行令牌。
    fn register(&self, directory: String) -> BoxFuture<'_, Result<CodexBridgeTicket, String>>;

    /// 登记重试提示的接收方，后登记的替换先登记的。
    fn onRetry(&self, sink: RetrySink);

    /// 登记代搜之前要问的一方，后登记的替换先登记的。
    fn onSearch(&self, gate: SearchGate);

    /// 进程退出或停服时吊销登记号与令牌，并取消在途生成。
    fn revoke(&self, ticketId: &str);

    /// 计算指定工程目录当前的 Coda 账号模型与自定义模型目录（供模型选择器与目录刷新使用）。
    fn catalog(&self, directory: String) -> BoxFuture<'_, CodexCodaCatalog>;
}
