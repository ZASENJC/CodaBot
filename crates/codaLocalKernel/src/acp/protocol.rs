//! ACP v1 JSON-RPC 2.0 双向异步传输客户端（over `stdio`）。

use super::process::ManagedAcpProcess;
use super::vendor::LaunchSpec;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

pub(super) fn acceptsInitialize(result: &Value, required: bool) -> bool {
    result.is_object() && match result.get("protocolVersion") {
        Some(version) => version.as_u64() == Some(1),
        None => !required,
    }
}

#[derive(Clone, Debug)]
pub struct JsonRpcError {
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

type PendingWaiter = oneshot::Sender<Result<Value, JsonRpcError>>;

/// 来自 ACP 内核进程的入站消息：单向通知、反向 RPC 请求（如 `session/request_permission`）或对本端请求的回复。
#[derive(Debug)]
pub enum InboundMessage {
    Notification {
        method: String,
        params: Value,
    },
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    /// 回复与通知同走一条通道、按到达顺序由入站循环交给等待方：等待方拿到回复时，它之前的通知
    /// （回放的历史、回合的最后几段增量）都已处理完。
    Reply {
        waiter: PendingWaiter,
        result: Result<Value, JsonRpcError>,
    },
    Closed {
        stderr: String,
    },
}
struct PendingState {
    closed: bool,
    waiters: HashMap<u64, PendingWaiter>,
}

type PendingMap = Arc<Mutex<PendingState>>;

struct PendingGuard<'a> {
    pending: &'a PendingMap,
    id: u64,
    active: bool,
}

impl<'a> PendingGuard<'a> {
    fn new(pending: &'a PendingMap, id: u64) -> Self {
        Self {
            pending,
            id,
            active: true,
        }
    }

    fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for PendingGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            self.pending.lock().waiters.remove(&self.id);
        }
    }
}

pub struct AcpConnection {
    pub(crate) support: crate::compatibility::Observed,
    pub(super) modelTicket: Option<String>,
    pub(super) grokCatalog: std::sync::OnceLock<Arc<super::grok::Catalog>>,
    process: Arc<ManagedAcpProcess>,
    /// 错误消息里指代该进程的称呼（如 `agy acp`）。
    label: &'static str,
    nextId: AtomicU64,
    closed: AtomicBool,
    pending: PendingMap,
}

impl AcpConnection {
    pub fn spawn(
        spec: &LaunchSpec,
        cwd: Option<&Path>,
        vendor: super::AcpVendorId,
        version: &str,
        models: Option<&super::grok::GrokModels>,
    ) -> std::io::Result<(Arc<Self>, mpsc::UnboundedReceiver<InboundMessage>)> {
        let label = vendor.processLabel();
        let (process, mut stdoutRx) =
            if vendor == super::AcpVendorId::Claude {
                let spec = spec.clone();
                let host = models.map(|m| m.host.clone());
                let dir = cwd.map(Path::to_owned);
                ManagedAcpProcess::adapter(move |rx, tx| super::claude::run(spec, host, dir, rx, tx))?
            } else {
                ManagedAcpProcess::spawn(&spec.program, &spec.args, &spec.env, cwd.or(spec.workDir.as_deref()), spec.cleanEnv)?
            };
        let process = Arc::new(process);
        let pending: PendingMap = Arc::new(Mutex::new(PendingState {
            closed: false,
            waiters: HashMap::new(),
        }));
        let conn = Arc::new(Self {
            support: crate::compatibility::Observed::new(vendor, version),
            modelTicket: spec.ticket.clone(),
            grokCatalog: Default::default(),
            process: process.clone(),
            label,
            nextId: AtomicU64::new(1),
            closed: AtomicBool::new(false),
            pending: pending.clone(),
        });

        let (inboundTx, inboundRx) = mpsc::unbounded_channel();
        let connRef = conn.clone();
        tokio::spawn(async move {
            while let Some(line) = stdoutRx.recv().await {
                let Ok(value) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                let Some(obj) = value.as_object() else {
                    continue;
                };
                let method = obj.get("method").and_then(Value::as_str);
                let id = obj.get("id");

                match (method, id) {
                    (Some(method), Some(id)) => {
                        let params = obj.get("params").cloned().unwrap_or(Value::Null);
                        let _ = inboundTx.send(InboundMessage::Request {
                            id: id.clone(),
                            method: method.to_owned(),
                            params,
                        });
                    }
                    (Some(method), None) => {
                        let params = obj.get("params").cloned().unwrap_or(Value::Null);
                        let _ = inboundTx.send(InboundMessage::Notification {
                            method: method.to_owned(),
                            params,
                        });
                    }
                    (None, Some(id)) => {
                        let reqId = id
                            .as_u64()
                            .or_else(|| id.as_str().and_then(|s| s.parse::<u64>().ok()));
                        if let Some(reqId) = reqId
                            && let Some(waiter) = pending.lock().waiters.remove(&reqId)
                        {
                            let result = if let Some(err) = obj.get("error").and_then(Value::as_object) {
                                let code = err
                                    .get("code")
                                    .and_then(Value::as_i64)
                                    .unwrap_or(-32603);
                                let message = err
                                    .get("message")
                                    .and_then(Value::as_str)
                                    .unwrap_or("ACP 请求失败")
                                    .to_owned();
                                let data = err.get("data").cloned();
                                Err(JsonRpcError {
                                    code,
                                    message,
                                    data,
                                })
                            } else {
                                Ok(obj.get("result").cloned().unwrap_or(Value::Null))
                            };
                            let _ = inboundTx.send(InboundMessage::Reply { waiter, result });
                        }
                    }
                    (None, None) => {}
                }
            }

            connRef.closed.store(true, Ordering::SeqCst);
            // Grok 的诊断输出可能包含浏览器登录地址和外部 MCP 配置。
            let stderr = if vendor == super::AcpVendorId::Grok {
                String::new()
            } else {
                process.stderrSummary()
            };
            let waiters: Vec<_> = {
                let mut state = pending.lock();
                state.closed = true;
                state.waiters.drain().map(|(_, tx)| tx).collect()
            };
            for tx in waiters {
                let _ = tx.send(Err(JsonRpcError {
                    code: -32099,
                    message: if stderr.is_empty() {
                        format!("{label} 进程已断开连接")
                    } else {
                        format!("{label} 进程已退出：{stderr}")
                    },
                    data: None,
                }));
            }
            let _ = inboundTx.send(InboundMessage::Closed { stderr });
        });

        Ok((conn, inboundRx))
    }

    pub fn isClosed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub async fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Option<Duration>,
    ) -> Result<Value, JsonRpcError> {
        if self.isClosed() {
            return Err(JsonRpcError {
                code: -32099,
                message: format!("{} 连接已关闭", self.label),
                data: None,
            });
        }
        // 已建立连接上也要执行最新限制，仍允许取消、关闭和完成既有回合的必要回执。
        let cleanup = matches!(method, "session/cancel" | "session/close" | "turn/interrupt" | "thread/unsubscribe"
            | "thread/backgroundTerminals/clean" | "thread/backgroundTerminals/list"
            | "thread/backgroundTerminals/terminate" | "thread/goal/clear" | "account/logout" | "auth/logout")
            || (method == "thread/goal/set" && params["status"] == "paused" && params.get("objective").is_none());
        if !cleanup && let Err(error) = self.support.require() {
            return Err(JsonRpcError { code: -32090, message: error.message, data: None });
        }
        let id = self.nextId.fetch_add(1, Ordering::SeqCst);
        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let line = serde_json::to_string(&payload).map_err(|err| JsonRpcError {
            code: -32603,
            message: format!("编码 ACP 请求失败：{err}"),
            data: None,
        })?;

        let (tx, rx) = oneshot::channel();
        {
            let mut state = self.pending.lock();
            if state.closed || self.isClosed() {
                return Err(JsonRpcError {
                    code: -32099,
                    message: format!("{} 连接已关闭", self.label),
                    data: None,
                });
            }
            state.waiters.insert(id, tx);
        }
        let mut guard = PendingGuard::new(&self.pending, id);

        if let Err(err) = self.process.sendLine(line) {
            return Err(JsonRpcError {
                code: -32099,
                message: err.to_owned(),
                data: None,
            });
        }

        let awaited = match timeout {
            Some(dur) => match tokio::time::timeout(dur, rx).await {
                Ok(res) => res,
                Err(_) => {
                    return Err(JsonRpcError {
                        code: -32098,
                        message: format!("ACP 请求 {method} 超时"),
                        data: None,
                    });
                }
            },
            None => rx.await,
        };
        guard.disarm();

        awaited.unwrap_or_else(|_| Err(JsonRpcError {
            code: -32099,
            message: format!("{} 响应通道中断", self.label),
            data: None,
        }))
    }

    pub fn notify(&self, method: &str, params: Value) -> Result<(), JsonRpcError> {
        let payload = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        let line = serde_json::to_string(&payload).map_err(|err| JsonRpcError {
            code: -32603,
            message: format!("编码 ACP 通知失败：{err}"),
            data: None,
        })?;
        self.process.sendLine(line).map_err(|err| JsonRpcError {
            code: -32099,
            message: err.to_owned(),
            data: None,
        })
    }

    pub fn respondResult(&self, id: Value, result: Value) -> Result<(), JsonRpcError> {
        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result,
        });
        let line = serde_json::to_string(&payload).map_err(|err| JsonRpcError {
            code: -32603,
            message: format!("编码 ACP 响应失败：{err}"),
            data: None,
        })?;
        self.process.sendLine(line).map_err(|err| JsonRpcError {
            code: -32099,
            message: err.to_owned(),
            data: None,
        })
    }

    pub fn respondError(&self, id: Value, code: i64, message: &str) -> Result<(), JsonRpcError> {
        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": code, "message": message },
        });
        let line = serde_json::to_string(&payload).map_err(|err| JsonRpcError {
            code: -32603,
            message: format!("编码 ACP 错误响应失败：{err}"),
            data: None,
        })?;
        self.process.sendLine(line).map_err(|err| JsonRpcError {
            code: -32099,
            message: err.to_owned(),
            data: None,
        })
    }

    pub fn shutdown(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.pending.lock().closed = true;
        self.process.shutdown();
    }
}
