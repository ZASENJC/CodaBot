//! 随内核会话签发的内存态授权：令牌只经 stdio 桥的环境变量交付、不落盘，吊销或停服即失效。
//! 工程记忆、论文与会话工具包共用。
use crate::{
    grantToken::{hashToken, newToken, sameHash},
    mcpServer::StdioEntry,
};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc};
use tokio_util::sync::CancellationToken;

/// 同时有效的授权上限，避免异常重试导致无限增长。空闲时从内核卸下的会话也留着授权，要按打开过的会话数留足。
const maxGrants: usize = 1536;

pub(crate) struct Grant<T> {
    pub id: String,
    pub scope: T,
    pub revoked: CancellationToken,
    tokenHash: String,
}

pub(crate) struct Grants<T> {
    /// 令牌前缀，`/mcp` 按它把请求分派给对应的工具包。
    prefix: &'static str,
    /// 交付令牌的环境变量名。
    env: &'static str,
    items: Mutex<HashMap<String, Arc<Grant<T>>>>,
}

impl<T> Grants<T> {
    pub fn new(prefix: &'static str, env: &'static str) -> Self {
        Self {
            prefix,
            env,
            items: Mutex::default(),
        }
    }

    /// 签发一份授权，返回授权 ID 与 `mcpServers` 条目。
    pub fn issue(&self, server: &str, port: u16, scope: T) -> Option<(String, Value)> {
        let entry = StdioEntry::currentExe()?;
        let token = newToken(self.prefix)?;
        let id = format!("{server}:{}", uuid::Uuid::new_v4().simple());
        let grant = Arc::new(Grant {
            id: id.clone(),
            scope,
            revoked: CancellationToken::new(),
            tokenHash: hashToken(&token),
        });
        {
            let mut items = self.items.lock();
            if items.len() >= maxGrants {
                return None;
            }
            items.insert(id.clone(), grant);
        }
        let mut args = entry.args;
        args.extend([
            "--url".to_owned(),
            format!("http://127.0.0.1:{port}/mcp"),
            "--token-env".to_owned(),
            self.env.to_owned(),
        ]);
        let server = json!({
            "name": server,
            "command": entry.command.to_string_lossy(),
            "args": args,
            "env": [{ "name": self.env, "value": token.as_str() }],
        });
        Some((id, server))
    }

    pub fn resolve(&self, token: &str) -> Option<Arc<Grant<T>>> {
        let digest = hashToken(token);
        self.items
            .lock()
            .values()
            .find(|grant| !grant.revoked.is_cancelled() && sameHash(&grant.tokenHash, &digest))
            .cloned()
    }

    #[cfg(feature = "harness")]
    pub fn get(&self, id: &str) -> Option<Arc<Grant<T>>> {
        self.items.lock().get(id).cloned()
    }

    pub fn revoke(&self, id: &str) {
        if let Some(grant) = self.items.lock().remove(id) {
            grant.revoked.cancel();
        }
    }

    pub fn clear(&self) {
        for (_, grant) in self.items.lock().drain() {
            grant.revoked.cancel();
        }
    }
}
