//! Grok 的 Coda 通道使用独立的工程配置和历史。原生进程从未拿到桥令牌。
use crate::{
    acp::{
        AcpError, LaunchSpec,
        api::{AcpConfigChoice, AcpConfigOption, AcpRouterStatus, AcpSessionSummary},
        timestamp::nowMs,
        vendor::BoxFuture,
    },
    codex::{
        CodexBridgeTicket, CodexCodaCatalog, CodexCodaModel,
        mapper::{buildRouterStatus, decodeModelValue, encodeModelValue, unixSecToRfc3339},
    },
};
use coda_core::storage::{FileKind, ScopedFiles, StorageError, WriteMode};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fmt::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

pub trait GrokModelHost: Send + Sync {
    fn issueClaude(&self, ticket: &str, model: &str) -> Result<zeroize::Zeroizing<String>, String>;
    fn releaseClaude(&self, token: &str);
    fn registerClaude(&self, directory: String)
    -> BoxFuture<'_, Result<CodexBridgeTicket, String>>;
    fn revokeClaude(&self, ticketId: &str);
    fn registerGrok(&self, directory: String) -> BoxFuture<'_, Result<CodexBridgeTicket, String>>;
    fn revokeGrok(&self, ticketId: &str);
}

// 同一个键用在配置表名、历史和 Responses 请求里。模型名、站点和供应商输入均不拼进 TOML。
pub fn modelKey(model: &CodexCodaModel) -> String {
    let value = encodeModelValue(&model.route, &model.id);
    format!("coda-{:x}", Sha256::digest(value.as_bytes()))
}

pub(crate) struct Catalog {
    choices: HashMap<String, AcpConfigChoice>,
    source: CodexCodaCatalog,
    pub router: AcpRouterStatus,
}

impl Catalog {
    pub(crate) fn keys(&self) -> Vec<String> {
        self.source.models.iter().map(modelKey).collect()
    }

    pub(crate) fn project(&self, options: &mut [AcpConfigOption]) {
        let Some(model) = options.iter_mut().find(|opt| opt.isModel()) else {
            return;
        };
        model.options = model
            .options
            .iter()
            .filter_map(|entry| self.choices.get(&entry.value).cloned())
            .collect();
        model.currentValue = self
            .choices
            .get(&model.currentValue)
            .map(|item| item.value.clone())
            .unwrap_or_default();
    }

    pub(crate) fn resolve(&self, value: &str) -> Option<String> {
        let (route, id) = decodeModelValue(value)?;
        let model = if route == "coda" {
            self.source.find(&route, &id)?
        } else {
            self.source
                .models
                .iter()
                .find(|m| m.route == route && m.id == id)?
        };
        Some(encodeModelValue(&model.route, &model.id))
    }

    pub(crate) fn key(&self, value: &str) -> Result<&str, AcpError> {
        self.choices
            .iter()
            .find(|(_, choice)| choice.value == value)
            .map(|(key, _)| key.as_str())
            .ok_or_else(|| AcpError::bad("ACP_CONFIG_FAILED", "请重新选择可用的 Coda 模型"))
    }
}

fn bridgeCatalog(catalog: &CodexCodaCatalog, code: &'static str) -> Result<Catalog, AcpError> {
    if catalog.models.is_empty() {
        return Err(AcpError::unavailable(
            code,
            "没有可用的 Coda 模型，请登录 Coda 或在设置中添加自定义模型",
        ));
    }
    let mut choices = HashMap::new();
    for model in &catalog.models {
        let key = modelKey(model);
        let group = if model.route == "coda" {
            "Coda 账号模型"
        } else {
            "Coda 自定义模型"
        };
        let choice = AcpConfigChoice {
            value: encodeModelValue(&model.route, &model.id),
            name: model.name.clone(),
            description: model.description.clone(),
            group: Some(model.route.clone()),
            groupName: Some(group.to_owned()),
        };
        choices.insert(key, choice);
    }
    Ok(Catalog {
        choices,
        source: catalog.clone(),
        router: buildRouterStatus(catalog, true),
    })
}

fn buildConfig(catalog: &CodexCodaCatalog, base: &str) -> Result<(String, Catalog), AcpError> {
    let projected = bridgeCatalog(catalog, "GROK_MODELS_UNAVAILABLE")?;
    let first = &catalog.models[0];
    let mut config = format!(
        "[models]\ndefault = \"{}\"\nallowed_models = [\"coda-*\"]\n\
        [shell_environment_policy]\nexclude = [\"CODA_GROK_BRIDGE_TOKEN\"]\n\
        [features]\nmanaged_config = false\ntelemetry = false\n",
        modelKey(first)
    );
    let mut seen = std::collections::HashSet::new();
    for model in &catalog.models {
        let key = modelKey(model);
        if !seen.insert(key.clone()) {
            continue;
        }
        let _ = writeln!(
            config,
            "[model.{key}]\nmodel = \"{key}\"\nbase_url = \"{base}\"\n\
            api_backend = \"responses\"\nenv_key = \"CODA_GROK_BRIDGE_TOKEN\"\n\
            max_retries = 0\nsupports_backend_search = false\ncontext_window = {}\nmax_completion_tokens = {}",
            model.contextWindow, model.maxTokens
        );
        let efforts: Vec<_> = model
            .reasoningLevels
            .iter()
            .filter(|(id, _)| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()))
            .map(|(id, _)| {
                format!(
                    "{{ value = \"{id}\", label = \"{id}\", default = {} }}",
                    model.defaultReasoning.as_ref() == Some(id)
                )
            })
            .collect();
        if !efforts.is_empty() {
            let _ = writeln!(config, "reasoning_efforts = [{}]", efforts.join(", "));
        }
    }
    Ok((config, projected))
}

const index: &str = "grokCodaSessions.json";
const indexLimit: usize = 64 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
pub(crate) struct SavedSession {
    #[serde(flatten)]
    pub summary: AcpSessionSummary,
    // 旧索引只有摘要，恢复时等用户明确选定模型。
    #[serde(default)]
    pub model: String,
}

type History = HashMap<String, SavedSession>;

pub struct GrokModels {
    pub(crate) projectHistory: std::sync::OnceLock<(String, Arc<crate::history::ProjectHistory>)>,
    pub(crate) host: Arc<dyn GrokModelHost>,
    root: PathBuf,
    writing: Mutex<()>,
}

fn copyTree(files: &ScopedFiles, from: &str, to: &str) -> Result<(), StorageError> {
    files.mkdir(to, true)?;
    for item in files.list(from)? {
        let (from, to) = (format!("{from}/{}", item.name), format!("{to}/{}", item.name));
        match item.kind {
            FileKind::Directory => copyTree(files, &from, &to)?,
            FileKind::File if !item.name.ends_with(".lock") => files.copy(&from, &to, false)?,
            _ => {}
        }
    }
    Ok(())
}

fn indexError() -> AcpError {
    AcpError::unavailable("INDEX_WRITE_FAILED", "无法读写本机内核的 Coda 会话索引")
}

impl GrokModels {
    pub(crate) fn new(root: &Path, host: Arc<dyn GrokModelHost>) -> Self {
        Self {
            projectHistory: Default::default(),
            host,
            root: root.to_owned(),
            writing: Mutex::new(()),
        }
    }

    fn files(&self) -> Result<ScopedFiles, AcpError> {
        std::fs::create_dir_all(&self.root).map_err(|_| indexError())?;
        ScopedFiles::openUnleased(&self.root).map_err(|_| indexError())
    }

    // 每次重新读取，索引损坏时保留原件，修复后无需重启。
    fn history(files: &ScopedFiles) -> Result<(History, Option<[u8; 32]>), AcpError> {
        match files.read(index, indexLimit) {
            Ok(bytes) => Ok((
                serde_json::from_slice(&bytes).map_err(|_| indexError())?,
                Some(Sha256::digest(&bytes).into()),
            )),
            Err(err) if err.code() == "ENOENT" => Ok((History::new(), None)),
            Err(_) => Err(indexError()),
        }
    }

    pub(crate) fn session(&self, id: &str) -> Result<Option<SavedSession>, AcpError> {
        Ok(Self::history(&self.files()?)?.0.remove(id))
    }

    pub(crate) fn list(&self, directory: &str) -> Result<Vec<AcpSessionSummary>, AcpError> {
        Ok(Self::history(&self.files()?)?
            .0
            .into_values()
            .map(|row| row.summary)
            .map(|mut item| {
                if let Some((key, history)) = self.projectHistory.get() {
                    item.cwd = history.native(key, &item.sessionId, &item.cwd,
                        crate::acp::timestamp::parseRfc3339Ms(&item.updatedAt));
                    history.observe(key, &item.sessionId, &item.cwd);
                }
                item
            })
            .filter(|item| item.cwd == directory)
            .collect())
    }

    // 只有发送才建立索引。标题更新和模型切换不创建空会话，也不把正文复制进索引。
    pub(crate) fn remember(
        &self,
        mut item: AcpSessionSummary,
        model: Option<String>,
        sending: bool,
    ) -> Result<(), AcpError> {
        let _guard = self.writing.lock();
        let files = self.files()?;
        let (mut rows, revision) = Self::history(&files)?;
        let previous = rows.get(&item.sessionId);
        if !sending && previous.is_none() {
            return Ok(());
        }
        let model = model
            .or_else(|| previous.map(|row| row.model.clone()))
            .ok_or_else(indexError)?;
        if let Some(old) = previous {
            if old.summary.cwd != item.cwd && !self.projectHistory.get().is_some_and(|(key, history)| {
                history.moved(key, &item.sessionId, &old.summary.cwd).as_ref() == Some(&item.cwd)
            }) {
                return Err(indexError());
            }
            if item.title.is_empty() {
                item.title.clone_from(&old.summary.title);
            }
            if !sending && old.summary.title == item.title && old.model == model {
                return Ok(());
            }
        }
        item.updatedAt = unixSecToRfc3339((nowMs() / 1000) as i64);
        item.running = false;
        item.background = false;
        rows.insert(
            item.sessionId.clone(),
            SavedSession {
                summary: item,
                model,
            },
        );
        Self::store(&files, &rows, revision)
    }

    fn store(files: &ScopedFiles, rows: &History, revision: Option<[u8; 32]>) -> Result<(), AcpError> {
        let bytes = serde_json::to_vec(rows).map_err(|_| indexError())?;
        if bytes.len() > indexLimit {
            return Err(indexError());
        }
        let mode = if revision.is_some() {
            WriteMode::Atomic
        } else {
            WriteMode::Exclusive
        };
        files
            .write(index, &bytes, mode, revision.as_ref())
            .map_err(|_| indexError())
    }

    /// Coda 模型通道按工程各有一份 `GROK_HOME`。工程换了文件夹时，先把原会话照原样拷进新工程那份，Grok 才能从它派生。
    pub(crate) fn bringSession(&self, id: &str, from: &str, to: &str) -> Result<(), AcpError> {
        let failed = || AcpError::unavailable("ACP_CARRY_FAILED", "没能把 Grok Build 会话带到新文件夹，原来的历史还在");
        let files = self.files()?;
        let home = |dir: &str| format!("grok/{:x}/sessions", Sha256::digest(dir.as_bytes()));
        let (source, target) = (home(from), home(to));
        // 目录名由 Grok 按工作目录编码，只按会话编号找，不自己拼。
        let folders = files.list(&source).map_err(|_| failed())?;
        let folder = folders.iter().find(|item| files.stat(&format!("{source}/{}/{id}", item.name)).is_ok()).ok_or_else(failed)?;
        copyTree(&files, &format!("{source}/{}/{id}", folder.name), &format!("{target}/{}/{id}", folder.name)).map_err(|_| failed())
    }

    /// 派生出的会话沿用原来的标题、模型和时间。
    pub(crate) fn renameSession(&self, old: &str, new: &str, directory: &str) -> Result<(), AcpError> {
        let _guard = self.writing.lock();
        let files = self.files()?;
        let (mut rows, revision) = Self::history(&files)?;
        let Some(mut row) = rows.remove(old) else { return Ok(()) };
        (row.summary.sessionId, row.summary.cwd) = (new.to_owned(), directory.to_owned());
        rows.insert(new.to_owned(), row);
        Self::store(&files, &rows, revision)
    }

    pub(crate) async fn prepareClaude(
        &self,
        directory: &str,
        spec: &mut LaunchSpec,
    ) -> Result<Arc<Catalog>, AcpError> {
        let relative = format!("projects/{:x}", Sha256::digest(directory.as_bytes()));
        self.files()?
            .mkdir(&relative, true)
            .map_err(|_| indexError())?;
        let home = self.root.join(relative);
        let ticket = self
            .host
            .registerClaude(directory.to_owned())
            .await
            .map_err(|e| AcpError::unavailable("CLAUDE_MODELS_UNAVAILABLE", e))?;
        let catalog = bridgeCatalog(&ticket.catalog, "CLAUDE_MODELS_UNAVAILABLE")
            .inspect_err(|_| self.host.revokeClaude(&ticket.id))?;
        let base = ticket.baseUrl.trim_end_matches("/v1");
        spec.env = vec![
            (
                "CLAUDE_CONFIG_DIR".into(),
                home.to_string_lossy().into_owned(),
            ),
            ("ANTHROPIC_BASE_URL".into(), base.into()),
            ("CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS".into(), "1".into()),
            (
                "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".into(),
                "1".into(),
            ),
            ("ENABLE_TOOL_SEARCH".into(), "false".into()),
            ("CLAUDE_CODE_DISABLE_AUTO_MEMORY".into(), "1".into()),
        ];
        spec.args
            .extend(["--setting-sources".into(), String::new()]);
        spec.ticket = Some(ticket.id);
        Ok(Arc::new(catalog))
    }

    pub(crate) async fn prepare(
        &self,
        directory: &str,
        spec: &mut LaunchSpec,
    ) -> Result<Arc<Catalog>, AcpError> {
        let ticket = self
            .host
            .registerGrok(directory.to_owned())
            .await
            .map_err(|e| AcpError::unavailable("GROK_MODELS_UNAVAILABLE", e))?;
        let relative = format!("grok/{:x}", Sha256::digest(directory.as_bytes()));
        let home = self.root.join(&relative);
        let result = buildConfig(&ticket.catalog, &ticket.baseUrl).and_then(|(config, catalog)| {
            let files = self.files()?;
            let exe = std::env::current_exe().map_err(|_| indexError())?;
            let command = serde_json::to_string(dunce::simplified(&exe)).map_err(|_| indexError())?;
            let policy = format!(
                "allow_managed_hooks_only = true\nallow_managed_mcp_servers_only = true\n\
                enable_all_project_mcp_servers = false\n[[allowed_mcp_servers]]\ncommand = {command}\n"
            );
            files.mkdir(&relative, true).map_err(|_| indexError())?;
            for (name, text) in [("managed_config.toml", policy), ("config.toml", config)] {
                files.write(&format!("{relative}/{name}"), text.as_bytes(), WriteMode::Atomic, None)
                    .map_err(|_| indexError())?;
            }
            Ok(Arc::new(catalog))
        });
        let catalog = result.inspect_err(|_| self.host.revokeGrok(&ticket.id))?;
        spec.cleanEnv = true;
        spec.env = vec![
            ("GROK_HOME".to_owned(), home.to_string_lossy().into_owned()),
            ("GROK_CLAUDE_MCPS_ENABLED".to_owned(), "false".to_owned()),
            ("GROK_CURSOR_MCPS_ENABLED".to_owned(), "false".to_owned()),
            (
                "CODA_GROK_BRIDGE_TOKEN".to_owned(),
                ticket.token.to_string(),
            ),
        ];
        spec.ticket = Some(ticket.id);
        Ok(catalog)
    }
}
