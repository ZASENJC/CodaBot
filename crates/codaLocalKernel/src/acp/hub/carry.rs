//! 工程换了文件夹以后，`dsh` 与 Grok 只肯在原目录续接会话。打开这类会话时用内核自己的分叉在新目录派生一份接着用：
//! 原会话的文件不动，只是不再列出，编号对应关系记在 [`crate::history::ProjectHistory`]。

use super::dshSession::askTimeout;
use super::*;
use crate::acp::dshHost::pluginAbsent;

/// 日志很长的会话要整份复制。
const carryTimeout: Duration = Duration::from_secs(120);

impl AcpHub {
    /// 会话已在新目录换了编号时，返回现在用的编号。
    pub(crate) fn carriedTo(&self, sessionId: &str) -> Option<String> {
        self.projectHistory.get()?.carried(self.vendor.key(), sessionId)
    }

    /// 会话现在归这个工程、内核却只肯在原目录续接时，返回原目录。
    pub(super) fn strandedIn(&self, sessionId: &str, directory: &str) -> Option<String> {
        matches!(self.vendor.id(), AcpVendorId::Dsh | AcpVendorId::Grok)
            .then(|| self.projectHistory.get()?.home(self.vendor.key(), sessionId, directory))
            .flatten()
    }

    /// 在新目录派生会话并返回新编号。调用方持有原会话的载入锁。
    pub(super) async fn carrySession(
        self: &Arc<Self>,
        sessionId: &str,
        home: &str,
        directory: &str,
        coda: bool,
    ) -> Result<String, AcpError> {
        // 工作流代开的子会话派生后仍是子会话：只读照样锁着，也不单独列出。
        let scope = SessionScope::default().restored(self.stepAccess(sessionId))?;
        // 派生和记编号期间，这个工程不能又换位置。
        let _moving = self.projectHistory.get().map(|history| history.gate(directory).try_read_owned()).transpose()
            .map_err(|_| AcpError::conflict("KERNEL_BUSY", "正在更换项目位置"))?;
        // 原目录的进程可能还开着它：先放下，没写完的内容才会落盘。
        let (conn, title) = match self.sessions.lock().get_mut(sessionId) {
            Some(state) if state.running() || state.background => {
                return Err(AcpError::conflict("ACP_TURN_RUNNING", "请先等待原目录的会话结束"));
            }
            Some(state) => {
                state.loaded = false;
                (state.conn.take(), state.title.clone())
            }
            None => Default::default(),
        };
        if let Some(conn) = conn.filter(|conn| !conn.isClosed()) {
            let _ = conn.request("session/close", json!({ "sessionId": sessionId }), Some(Duration::from_secs(10))).await;
        }
        let conn = self.ensureWorkspaceConnected(directory, scope, coda).await?;
        if self.vendor.id() == AcpVendorId::Grok && !coda {
            self.requireGrokLogin()?;
        }
        let failed = |reason: String| {
            AcpError::badGateway("ACP_CARRY_FAILED", format!("没能把会话带到新文件夹：{reason}。原来的历史还在，可在本地项目设置里换回 {home} 后打开"))
        };
        let next = if self.vendor.id() == AcpVendorId::Dsh {
            let made = self.callCarry(&conn, sessionId, directory).await.map_err(failed)?;
            made["sessionId"].as_str().map(str::to_owned)
        } else {
            let saved = self.vendor.grokModels().filter(|_| coda);
            if let Some(models) = saved {
                models.bringSession(sessionId, home, directory)?;
            }
            let params = json!({ "sourceSessionId": sessionId, "sourceCwd": home, "newCwd": directory });
            let made = conn.request("_x.ai/session/fork", params, Some(carryTimeout)).await.map_err(|err| failed(err.message))?;
            let next = made["newSessionId"].as_str().or_else(|| made["result"]["newSessionId"].as_str()).map(str::to_owned);
            if let (Some(models), Some(next)) = (saved, &next) {
                models.renameSession(sessionId, next, directory)?;
            }
            next
        };
        let next = next.filter(|id| super::super::generic::validSessionId(id)).ok_or_else(|| failed("内核没有返回新会话".to_owned()))?;
        if scope.step.is_some() && let Err(error) = self.steps.rename(sessionId, &next) {
            self.hideSession(&next);
            return Err(error);
        }
        // 读过不可信内容的标记跟着走，要赶在载入签发工具包之前。
        let tainted = self.sessionTainted(sessionId);
        let old = {
            let _order = self.liveOrder.lock();
            let mut sessions = self.sessions.lock();
            let mut state = SessionState::new(next.clone(), directory.to_owned(), scope);
            (state.tainted, state.title) = (tainted, title);
            // 走哪条通道按它判断，载入时会再取一次。
            state.grokCatalog = conn.grokCatalog.get().cloned();
            sessions.entry(next.clone()).or_insert(state);
            sessions.remove(sessionId).and_then(|mut state| self.takeGrant(&mut state))
        };
        self.revokeGrant(old);
        self.streams.setScope(&next, scope);
        self.removeSessionDir(sessionId);
        self.historyProbes.lock().remove(sessionId);
        self.recordSessionDir(&next, directory);
        let save = self.projectHistory.get().and_then(|history| history.carry(self.vendor.key(), sessionId, &next, directory));
        if let Some(save) = save {
            let _ = tokio::task::spawn_blocking(save).await;
        }
        Ok(next)
    }

    /// 刚启动的 `dsh` 要过一会儿随附插件才连上，连上之前不会下发，隔一会儿再试。
    async fn callCarry(&self, conn: &Arc<AcpConnection>, sessionId: &str, directory: &str) -> Result<Value, String> {
        let deadline = Instant::now() + askTimeout;
        loop {
            let made = self.callDsh(conn, sessionId, "carry", json!({ "cwd": directory }), carryTimeout).await;
            if conn.isClosed() || Instant::now() > deadline || !matches!(&made, Err(reason) if reason == pluginAbsent) {
                return made;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
}
