//! 官方 Claude Code 的双向 stream-json 与 Harness 会话协议之间的适配。
use super::{
    AcpError, AcpVendor, AcpVendorId, LaunchSpec, SessionFeatures, VendorFeatures, VendorProbe,
    agy::augmentedPathEnv,
    api::{AcpSettings, AcpSettingsUpdateRequest},
    process::{ManagedAcpProcess, captureWithEnvironment},
    vendor::{BoxFuture, isExecutableFile},
};
use crate::scope::AccessLevel;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::Duration,
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, error::TryRecvError};
use uuid::Uuid;

pub struct ClaudeVendor {
    bridge: super::grok::GrokModels,
}
impl ClaudeVendor {
    pub fn new(root: &Path, host: std::sync::Arc<dyn super::grok::GrokModelHost>) -> Self {
        Self {
            bridge: super::grok::GrokModels::new(&root.join("claude"), host),
        }
    }
}
const launchArgs: [&str; 10] = [
    "-p",
    "--verbose",
    "--input-format",
    "stream-json",
    "--output-format",
    "stream-json",
    "--include-partial-messages",
    "--permission-prompt-tool",
    "stdio",
    "--strict-mcp-config",
];
pub fn resolveBinary(configured: &str) -> Result<PathBuf, AcpError> {
    let configured = configured.trim();
    if !configured.is_empty() {
        let path = PathBuf::from(coda_core::path::normalizeDirectoryInput(configured));
        if !path.is_absolute() || !isExecutableFile(&path) {
            return Err(AcpError::bad(
                "CLAUDE_PATH_INVALID",
                "请指定 claude 可执行文件的绝对路径",
            ));
        }
        if cfg!(windows) && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("cmd")) {
            return path.parent().and_then(|dir| crate::kernels::npmEntry(AcpVendorId::Claude, dir))
                .filter(|_| path.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("claude")))
                .ok_or_else(|| AcpError::bad("CLAUDE_PATH_INVALID", "请指定官方 npm 安装的入口或原生可执行程序"));
        }
        return Ok(path);
    }
    let name = format!("claude{}", std::env::consts::EXE_SUFFIX);
    let extra = std::env::home_dir().map(|home| home.join(".local").join("bin"));
    std::env::split_paths(&augmentedPathEnv())
        .chain(extra)
        .filter(|dir| dir.is_absolute())
        .find_map(|dir| {
            let path = dir.join(&name);
            isExecutableFile(&path).then_some(path)
                .or_else(|| crate::kernels::npmEntry(AcpVendorId::Claude, &dir))
        })
        .ok_or_else(|| {
            AcpError::notFound(
                "CLAUDE_NOT_FOUND",
                "请安装官方 Claude Code CLI，或指定 claude 的绝对路径",
            )
        })
}

/// 版本和必需命令探测也用于更新前核对暂存包。
pub fn probeBinary(binary: PathBuf) -> Result<VendorProbe, AcpError> {
    let (program, lead) = crate::kernels::vendorCommand(AcpVendorId::Claude, &binary)?;
    let mut args: Vec<_> = lead.iter().map(String::as_str).collect();
    args.push("--version");
    let version = captureWithEnvironment(&program, &args, &[], Duration::from_secs(5), 65536, true)
        .map_err(|_| AcpError::unavailable("CLAUDE_PROBE_FAILED", "无法运行 Claude Code CLI"))?;
    let version = version
        .stdout
        .trim()
        .strip_suffix(" (Claude Code)")
        .filter(|_| version.success)
        .ok_or_else(|| {
            AcpError::unavailable("CLAUDE_PROBE_FAILED", "未识别到官方 Claude Code CLI")
        })?;
    Ok(VendorProbe {
        binary,
        version: version.into(),
        supported: true,
        verified: vec![],
        supportsProcessPerSession: false,
    })
}

impl AcpVendor for ClaudeVendor {
    fn id(&self) -> AcpVendorId {
        AcpVendorId::Claude
    }

    fn features(&self) -> VendorFeatures {
        VendorFeatures {
            replay: true,
            steering: false,
            modes: false,
            plan: false,
            elicit: true,
            fork: false,
            usage: false,
            auth: true,
            historyLog: false,
            actions: &[],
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
        _: Option<&'a str>,
    ) -> BoxFuture<'a, Result<LaunchSpec, AcpError>> {
        Box::pin(async move {
            let (program, mut args) = crate::kernels::vendorCommand(AcpVendorId::Claude, &probe.binary)?;
            args.extend(self.previewArgs(settings));
            Ok(LaunchSpec {
                program,
                args,
                displayArgs: self.previewArgs(settings),
                env: vec![],
                cleanEnv: true,
                cleanup: vec![],
                ticket: None,
                workDir: None,
            })
        })
    }
    fn grokModels(&self) -> Option<&super::grok::GrokModels> {
        Some(&self.bridge)
    }
    fn released(&self, spec: &LaunchSpec) {
        if let Some(ticket) = &spec.ticket {
            self.bridge.host.revokeClaude(ticket);
        }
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

type Output = UnboundedSender<String>;
fn send(out: &Output, value: Value) {
    let _ = out.send(value.to_string());
}
fn update(out: &Output, sid: &str, value: Value) {
    send(
        out,
        json!({"method":"session/update","params":{"sessionId":sid,"update":value}}),
    );
}
fn reply(out: &Output, id: &Value, result: Result<Value, &str>) {
    if id.is_null() {
        return;
    }
    send(
        out,
        match result {
            Ok(v) => json!({"id":id,"result":v}),
            Err(message) => json!({"id":id,"error":{"code":-32603,"message":message}}),
        },
    );
}

fn bridgeHome(root: &str, dir: &Path) -> Option<PathBuf> {
    use sha2::{Digest, Sha256};
    let path = Path::new(root).parent()?.join(format!("{:x}", Sha256::digest(dir.to_str()?.as_bytes())));
    (!path.is_symlink()).then_some(path)
}

fn projectSlug(dir: &Path) -> Option<String> {
    let slug: String = dir
        .to_str()?
        .encode_utf16()
        .map(|v| {
            if v < 128 && (v as u8).is_ascii_alphanumeric() {
                v as u8 as char
            } else {
                '-'
            }
        })
        .collect();
    (!slug.is_empty()).then_some(slug)
}

fn project(dir: &Path, spec: &LaunchSpec) -> Option<PathBuf> {
    let slug = projectSlug(dir)?;
    let home = match spec.env.iter().find(|(k, _)| k == "CLAUDE_CONFIG_DIR") {
        Some((_, home)) => bridgeHome(home, dir)?,
        None => std::env::home_dir()?.join(".claude"),
    };
    let root = home.join("projects").join(slug);
    (!root.is_symlink()).then_some(root)
}
/// 桥接模式的配置按工程隔离。换文件夹后首次续接，只在新配置目录写入已核对过 ID 和来源的单条会话；
/// 那里有搬走之前留下的旧内容时换成新的。
fn copyTranscript(home: &str, old: &Path, dir: &Path, sid: &str) -> Result<(), &'static str> {
    use coda_core::storage::{ScopedFiles, WriteMode};
    let error = "无法将 Claude Code 会话转录导入当前工程";
    let source = ScopedFiles::openUnleased(&bridgeHome(home, old).ok_or(error)?).map_err(|_| error)?;
    let target = ScopedFiles::openUnleased(Path::new(home)).map_err(|_| error)?;
    let folder = format!("projects/{}", projectSlug(dir).ok_or(error)?);
    let from = format!("projects/{}/{sid}.jsonl", projectSlug(old).ok_or(error)?);
    target.mkdir(&folder, true).map_err(|_| error)?;
    target.writeStreamingAtomic(&format!("{folder}/{sid}.jsonl"), WriteMode::Atomic, None, |output| {
        source.readStreaming(&from, |input| {
            let mut matched = false;
            let mut reader = BufReader::new(input);
            let mut line = Vec::new();
            while reader.read_until(b'\n', &mut line)? != 0 {
                if let Ok(mut row) = serde_json::from_slice::<Value>(&line)
                    && row["sessionId"] == sid && row["cwd"].as_str().map(Path::new) == Some(old)
                {
                    matched |= matches!(row["type"].as_str(), Some("user" | "assistant")) && row["isSidechain"] != true;
                    row["cwd"] = json!(dir);
                    serde_json::to_writer(&mut *output, &row)?;
                    output.write_all(b"\n")?;
                } else {
                    output.write_all(&line)?;
                }
                line.clear();
            }
            if !matched { return Err(std::io::ErrorKind::InvalidData.into()); }
            Ok(())
        }).map_err(std::io::Error::other)
    }).map_err(|_| error)?;
    Ok(())
}

/// 会话的转录在哪个目录名下。Coda 模型通道每个工程各存一份，工程换过文件夹的以最后写过的那份为准；一样新时用现在的目录。
fn latestPlace(dir: &Path, earlier: &[Value], sid: &str, spec: &LaunchSpec) -> Option<PathBuf> {
    earlier
        .iter()
        .filter_map(Value::as_str)
        .map(Path::new)
        .filter(|old| *old != dir)
        .chain(std::iter::once(dir))
        .filter(|place| records(place, sid, spec).is_some())
        .max_by_key(|place| {
            let file = project(place, spec)?.join(format!("{sid}.jsonl"));
            file.metadata().and_then(|meta| meta.modified()).ok()
        })
        .map(Path::to_path_buf)
}

fn records(dir: &Path, sid: &str, spec: &LaunchSpec) -> Option<impl Iterator<Item = Value>> {
    if Uuid::parse_str(sid).ok()?.to_string() != sid {
        return None;
    }
    let path = project(dir, spec)?.join(format!("{sid}.jsonl"));
    if path.is_symlink() || !path.is_file() {
        return None;
    }
    let mut rows = BufReader::new(std::fs::File::open(path).ok()?)
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| serde_json::from_str::<Value>(&line).ok())
        .filter(|row| {
            matches!(row["type"].as_str(), Some("assistant" | "user")) && row["isSidechain"] != true
        });
    let first = rows.next()?;
    if first["cwd"].as_str().map(Path::new) != Some(dir) || first["sessionId"] != sid {
        return None;
    }
    let id = sid.to_owned();
    Some(
        std::iter::once(first)
            .chain(rows)
            .filter(move |row| row["sessionId"] == id),
    )
}
fn history(dir: &Path, spec: &LaunchSpec) -> Value {
    let mut rows = Vec::new();
    if let Some(files) = project(dir, spec).and_then(|p| p.read_dir().ok()) {
        for file in files.flatten() {
            let path = file.path();
            let Some(sid) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if path.extension().is_none_or(|e| e != "jsonl") {
                continue;
            }
            let Some(first) = records(dir, sid, spec).and_then(|mut r| r.next()) else {
                continue;
            };
            let content = &first["message"]["content"];
            let title = content
                .as_str()
                .or_else(|| content[0]["text"].as_str())
                .unwrap_or("")
                .chars()
                .take(120)
                .collect::<String>();
            let time = file
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or_default();
            rows.push((
                time,
                json!({"sessionId":sid,"cwd":dir,"title":title,"createdAt":first["timestamp"],
                    "updatedAt":super::dshLog::isoFromMs(time as i64)}),
            ));
        }
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r.0));
    json!({"sessions":rows.into_iter().map(|r|r.1).collect::<Vec<_>>()})
}

fn chunk(out: &Output, sid: &str, kind: &str, text: &Value) {
    if text.as_str().is_some_and(|s| !s.is_empty()) {
        update(
            out,
            sid,
            json!({"sessionUpdate":kind,"content":{"type":"text","text":text}}),
        );
    }
}
fn message(out: &Output, sid: &str, row: &Value, streamed: bool, replay: bool) {
    let user = row["type"] == "user";
    let kind = if user {
        "user_message_chunk"
    } else {
        "agent_message_chunk"
    };
    let content = &row["message"]["content"];
    if replay && row["isMeta"] != true {
        chunk(out, sid, kind, content)
    }
    for b in content.as_array().into_iter().flatten() {
        match b["type"].as_str() {
            Some("text") if !streamed && (!user || replay) => chunk(out, sid, kind, &b["text"]),
            Some("image") if user && replay && row["isMeta"] != true && b["source"]["type"] == "base64" => {
                let source = &b["source"];
                update(out, sid, json!({
                    "sessionUpdate": kind,
                    "content": {"type": "image", "mimeType": source["media_type"]}
                }));
            }
            Some("thinking") if !streamed => chunk(out, sid, "agent_thought_chunk", &b["thinking"]),
            Some("tool_use") => update(
                out,
                sid,
                json!({"sessionUpdate":"tool_call","toolCallId":b["id"],"name":b["name"],"title":b["name"],"rawInput":b["input"],"status":"in_progress"}),
            ),
            Some("tool_result") => {
                let blocks = match &b["content"] {
                    Value::String(text) => vec![json!({"type":"text","text":text})],
                    Value::Array(items) => items.iter().filter_map(|item| {
                        let source = &item["source"];
                        match item["type"].as_str()? {
                            "text" => Some(json!({"type":"text","text":item["text"]})),
                            "image" if source["type"] == "base64" => Some(json!({
                                "type":"image","mimeType":source["media_type"],"data":source["data"]
                            })),
                            _ => None,
                        }
                    }).collect(),
                    _ => Vec::new(),
                };
                update(
                    out,
                    sid,
                    json!({"sessionUpdate":"tool_call_update","toolCallId":b["tool_use_id"],"status":if b["is_error"]==true{"failed"}else{"completed"},"content":blocks}),
                )
            }
            _ => {}
        }
    }
}

#[derive(Default)]
struct Session {
    historyDirectory: Option<PathBuf>,
    model: String,
    keys: Vec<String>,
    servers: Value,
    effort: String,
    plan: bool,
    chrome: String,
    resume: bool,
    turn: Option<Turn>,
}
type Host = std::sync::Arc<dyn super::grok::GrokModelHost>;
struct Lease {
    host: Host,
    token: zeroize::Zeroizing<String>,
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.host.releaseClaude(&self.token);
    }
}
struct Turn {
    lease: Option<Lease>,
    child: ManagedAcpProcess,
    lines: UnboundedReceiver<String>,
    id: Value,
    streamed: bool,
    waiting: Option<String>,
    permissions: HashMap<String, (Value, Value, Vec<crate::parts::QuestionMeta>)>,
}
const models: [&str; 4] = ["default", "sonnet", "opus", "haiku"];
const efforts: [&str; 6] = ["default", "low", "medium", "high", "xhigh", "max"];
impl Session {
    fn cancel(&mut self, out: &Output) {
        if let Some(mut turn) = self.turn.take() {
            turn.lease.take();
            turn.child.shutdown();
            reply(out, &turn.id, Ok(json!({"stopReason":"cancelled"})));
        }
    }

    fn options(&self) -> Value {
        let select = |id: &str, name: &str, current: &str, choices: &[&str]| json!({"type":"select","id":id,"category":id,"name":name,"currentValue":if current.is_empty(){"default"}else{current},"options":choices.iter().map(|v|json!({"value":v,"name":if *v=="default"{"CLI 默认"}else{v}})).collect::<Vec<_>>()});
        let keys = self.keys.iter().map(String::as_str).collect::<Vec<_>>();
        json!([
            select("model","模型",&self.model,if keys.is_empty(){&models}else{&keys}),
            select("reasoning_effort", "思考强度", &self.effort, &efforts),
            crate::parts::collaborationOption(self.plan.then_some("plan")),
            {
                "type":"select", "id":"claudeChrome", "name":"Claude in Chrome",
                "currentValue":if self.chrome.is_empty() { "default" } else { &self.chrome },
                "options":[
                    {"value":"default","name":"Chrome 跟随 CLI"},
                    {"value":"on","name":"启用 Chrome"},
                    {"value":"off","name":"停用 Chrome"}
                ]
            }
        ])
    }
    fn start(
        &mut self,
        spec: &LaunchSpec,
        host: Option<&Host>,
        dir: &Path,
        sid: &str,
        id: &Value,
        p: &Value,
    ) -> Result<(), &'static str> {
        if self.turn.is_some() {
            return Err("会话正在运行");
        }
        let current = coda_core::path::canonicalizePath(dir).map_err(|_| "工程目录已不可用")?;
        if current != dir || !current.is_dir() {
            return Err("工程目录已变更，请重新打开工程");
        }
        let mut args = spec.args.clone();
        for (flag, value) in [("--model", &self.model), ("--effort", &self.effort)] {
            if !value.is_empty() && value != "default" {
                args.extend([flag.into(), value.clone()]);
            }
        }
        match self.chrome.as_str() {
            "on" => args.push("--chrome".into()),
            "off" => args.push("--no-chrome".into()),
            _ => {}
        }
        let mut exists = records(dir, sid, spec).is_some();
        if let Some(old) = self.historyDirectory.clone() && records(&old, sid, spec).is_some() {
            if let Some((_, home)) = spec.env.iter().find(|(key, _)| key == "CLAUDE_CONFIG_DIR") {
                copyTranscript(home, &old, dir, sid)?;
                // 之后都写在这里，不能再拿旧的盖回来。
                self.historyDirectory = None;
                exists = records(dir, sid, spec).is_some();
            } else {
                exists = true;
            }
        }
        if self.resume && !exists {
            return Err("未找到属于当前工程的 Claude Code 历史");
        }
        args.extend([
            if exists { "--resume" } else { "--session-id" }.into(),
            sid.into(),
            "--permission-mode".into(),
            if self.plan { "plan" } else { "default" }.into(),
        ]);
        let content = p["prompt"]
            .as_array()
            .ok_or("无效消息")?
            .iter()
            .map(|b| match b["type"].as_str() {
                Some("text") => Ok(b.clone()),
                Some("image") => Ok(json!({
                    "type":"image",
                    "source":{"type":"base64","media_type":b["mimeType"],"data":b["data"]}
                })),
                _ => Err("Claude Code 不支持该附件"),
            })
            .collect::<Result<Vec<_>, _>>()?;
        // Claude 每轮启动进程。外部安装器可能已替换上一轮的程序。
        let binary = if cfg!(windows) && spec.program.file_name().is_some_and(|f| f.eq_ignore_ascii_case("node.exe")) {
            PathBuf::from(spec.args.first().ok_or("缺少 Claude Code 入口")?)
        } else {
            spec.program.clone()
        };
        let installed = probeBinary(binary).map_err(|_| "无法确认当前 Claude Code 版本")?;
        crate::manifest::require(AcpVendorId::Claude, &installed.version)
            .map_err(|_| "当前 Claude Code 版本不兼容，请在本机内核中查看详情")?;
        let mut env = spec.env.clone();
        let lease = if let Some(ticket) = spec.ticket.as_deref() {
            let host = host.ok_or("Coda 模型桥不可用")?.clone();
            let token = host
                .issueClaude(ticket, &self.model)
                .map_err(|_| "Coda 模型授权已失效")?;
            env.push(("ANTHROPIC_AUTH_TOKEN".into(), token.to_string()));
            Some(Lease { host, token })
        } else {
            None
        };
        let (child, lines) =
            ManagedAcpProcess::spawn(&spec.program, &args, &env, Some(dir), spec.cleanEnv)
                .map_err(|_| "无法启动 Claude Code")?;
        let prompt=json!({"type":"user","message":{"role":"user","content":content},"parent_tool_use_id":null,"session_id":sid}).to_string();
        let waiting = if self.servers.as_object().is_some_and(|m| !m.is_empty()) {
            child.sendLine(json!({"type":"control_request","request_id":"servers","request":{"subtype":"mcp_set_servers","servers":self.servers}}).to_string())?;
            Some(prompt)
        } else {
            child.sendLine(prompt)?;
            None
        };
        self.turn = Some(Turn {
            lease,
            child,
            lines,
            id: id.clone(),
            streamed: false,
            waiting,
            permissions: HashMap::new(),
        });
        Ok(())
    }
}
impl Turn {
    fn answer(&self, request: &Value, input: &Value, allow: bool) -> Result<(), &'static str> {
        let result = if allow {
            json!({"behavior":"allow","updatedInput":input})
        } else {
            json!({"behavior":"deny","message":"用户拒绝了此次操作"})
        };
        self.child.sendLine(json!({"type":"control_response","response":{"subtype":"success","request_id":request,"response":result}}).to_string())
    }
    fn poll(&mut self, out: &Output, sid: &str) -> Option<Result<Value, &'static str>> {
        for _ in 0..128 {
            let line = match self.lines.try_recv() {
                Ok(line) => line,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    return Some(Err("Claude Code 已断开，请检查 CLI 版本和登录状态"));
                }
            };
            let Ok(row) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            match row["type"].as_str() {
                Some("control_response") if row["response"]["request_id"] == "servers" => {
                    let response = &row["response"];
                    if response["subtype"] != "success"
                        || response["response"]["errors"]
                            .as_object()
                            .is_some_and(|errors| !errors.is_empty())
                    {
                        return Some(Err("Claude Code 未能加载 Coda 工具包"));
                    }
                    if let Some(prompt) = self.waiting.take()
                        && self.child.sendLine(prompt).is_err()
                    {
                        return Some(Err("Claude Code 输入已关闭"));
                    }
                }
                Some("control_request") => {
                    let r = &row["request"];
                    if r["subtype"] != "can_use_tool"
                        || !r["input"].is_object()
                        || !r["tool_name"].is_string()
                    {
                        let _ = self.answer(&row["request_id"], &Value::Null, false);
                        continue;
                    }
                    let key = Uuid::new_v4().to_string();
                    let input = r["input"].clone();
                    let request = row["request_id"].clone();
                    if r["tool_name"] == "AskUserQuestion" {
                        let mut questions =
                            input["questions"].as_array().cloned().unwrap_or_default();
                        for q in &mut questions {
                            if q.is_object() {
                                q["id"] = q["question"].clone();
                            }
                        }
                        if let Some((schema, meta)) = crate::parts::questionForm(&questions) {
                            self.permissions.insert(key.clone(), (request, input, meta));
                            send(
                                out,
                                json!({"id":key,"method":"session/elicit","params":{
                                    "sessionId":sid,"toolCallId":r["tool_use_id"],"message":"Claude Code 提问","requestedSchema":schema
                                }}),
                            );
                        } else {
                            let _ = self.answer(&request, &input, false);
                        }
                        continue;
                    }
                    self.permissions
                        .insert(key.clone(), (request, input, Vec::new()));
                    send(
                        out,
                        json!({"id":key,"method":"session/request_permission","params":{"sessionId":sid,"toolCall":{"toolCallId":r["tool_use_id"].as_str().unwrap_or(&key),"name":r["tool_name"],"title":r["tool_name"],"rawInput":r["input"]},"options":[{"optionId":"allow","name":"允许一次","kind":"allow_once"},{"optionId":"deny","name":"拒绝","kind":"reject_once"}]}}),
                    );
                }
                Some("stream_event") => {
                    let d = &row["event"]["delta"];
                    match d["type"].as_str() {
                        Some("text_delta") => {
                            self.streamed = true;
                            chunk(out, sid, "agent_message_chunk", &d["text"])
                        }
                        Some("thinking_delta") => {
                            self.streamed = true;
                            chunk(out, sid, "agent_thought_chunk", &d["thinking"])
                        }
                        _ => {}
                    }
                }
                Some("assistant" | "user") => {
                    message(out, sid, &row, self.streamed, false);
                    if row["type"] == "assistant" {
                        self.streamed = false
                    }
                }
                Some("result") => {
                    if row["is_error"] == true || row["subtype"] != "success" {
                        return Some(Err("Claude Code 回合失败，请检查终端登录、模型与额度"));
                    }
                    let u = &row["usage"];
                    return Some(Ok(
                        json!({"stopReason":"end_turn","usage":{"inputTokens":u["input_tokens"],"outputTokens":u["output_tokens"],"cachedReadTokens":u["cache_read_input_tokens"],"cachedWriteTokens":u["cache_creation_input_tokens"],"totalTokens":u["input_tokens"].as_u64().unwrap_or_default().saturating_add(u["output_tokens"].as_u64().unwrap_or_default())}}),
                    ));
                }
                _ => {}
            }
        }
        None
    }
}

struct Bridge {
    host: Option<Host>,
    spec: LaunchSpec,
    dir: Option<PathBuf>,
    sessions: HashMap<String, Session>,
    out: Output,
}
impl Bridge {
    fn request(&mut self, req: &Value) -> Result<Option<Value>, &'static str> {
        let p = &req["params"];
        let id = &req["id"];
        let Some(method) = req["method"].as_str() else {
            for turn in self.sessions.values_mut().filter_map(|s| s.turn.as_mut()) {
                if let Some((request, mut input, questions)) =
                    turn.permissions.remove(id.as_str().unwrap_or_default())
                {
                    if !questions.is_empty() {
                        let answers =
                            crate::parts::readAnswers(&questions, req["result"].get("content"));
                        let mut values = serde_json::Map::new();
                        for a in answers {
                            let text = a
                                .selected
                                .into_iter()
                                .chain(a.written)
                                .collect::<Vec<_>>()
                                .join(", ");
                            if !text.is_empty() {
                                values.insert(a.questionId.into(), json!(text));
                            }
                        }
                        let accept =
                            req["result"]["action"] == "accept" && values.len() == questions.len();
                        input["answers"] = Value::Object(values);
                        turn.answer(&request, &input, accept)?;
                        break;
                    }
                    let outcome = &req["result"]["outcome"];
                    turn.answer(
                        &request,
                        &input,
                        outcome["outcome"] == "selected" && outcome["optionId"] == "allow",
                    )?;
                    break;
                }
            }
            return Ok(None);
        };
        if method == "claude/auth" {
            let mut args = Vec::new();
            if self.spec.program.file_name().is_some_and(|file| file.eq_ignore_ascii_case("node.exe")) {
                args.push(self.spec.args.first().ok_or("缺少 Claude Code 入口")?.as_str());
            }
            args.extend(["auth", "status", "--json"]);
            let status = captureWithEnvironment(
                &self.spec.program,
                &args,
                &self.spec.env,
                Duration::from_secs(5),
                65536,
                self.spec.cleanEnv,
            )
            .map_err(|_| "无法获取 Claude Code 登录状态")?;
            let auth = crate::quota::parseClaudeAuthStatus(&status.stdout);
            return Ok(Some(json!({"loggedIn":auth.loggedIn,"tier":auth.tier})));
        }
        if method == "initialize" {
            return Ok(Some(
                json!({"protocolVersion":1,"agentInfo":{"name":"Claude Code"},"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"list":{}},"promptCapabilities":{"image":true}}}),
            ));
        }
        if method == "session/list" {
            let dir = Path::new(p["cwd"].as_str().ok_or("缺少工程目录")?);
            return Ok(Some(history(dir, &self.spec)));
        }
        let dir = self.dir.as_deref().ok_or("缺少工作区")?;
        let sid = p["sessionId"].as_str().unwrap_or_default();
        if matches!(method, "session/new" | "session/load") {
            if p["cwd"].as_str().map(Path::new) != Some(dir) {
                return Err("工程目录不匹配");
            }
            let loading = method == "session/load";
            let mut resume = false;
            let mut historyDirectory = None;
            let key = if loading {
                let existing = self.sessions.get(sid);
                if existing.is_some_and(|s| s.turn.is_some()) {
                    return Err("会话正在运行");
                }
                let earlier = p["historyDirectories"].as_array().map(Vec::as_slice).unwrap_or_default();
                let place = latestPlace(dir, earlier, sid, &self.spec);
                historyDirectory = place.clone().filter(|place| place != dir);
                let rows = place.as_deref().and_then(|place| records(place, sid, &self.spec));
                if let Some(rows) = rows {
                    resume = true;
                    for row in rows {
                        message(&self.out, sid, &row, false, true)
                    }
                } else if existing.is_none_or(|s| s.resume) {
                    return Err("未找到当前工程的 Claude Code 会话");
                }
                // 工具包变更时只允许本连接已创建的空草稿在没有日志时刷新授权。
                sid.to_owned()
            } else {
                Uuid::new_v4().to_string()
            };
            let session = self.sessions.entry(key.clone()).or_default();
            session.historyDirectory = historyDirectory;
            session.resume = resume;
            // 工程连接重建时从中枢恢复同一会话的选项，不采信日志里的启动参数。
            if loading {
                let previous = &p["previous"];
                session.plan = previous[crate::parts::planOptionId] == "plan";
                if let Some(value @ ("on" | "off" | "default")) = previous["claudeChrome"].as_str()
                {
                    session.chrome = value.into();
                }
                if let Some(value) = previous["reasoning_effort"]
                    .as_str()
                    .filter(|v| efforts.contains(v))
                {
                    session.effort = value.into();
                }
                if let Some(value) = previous["model"].as_str().filter(|v| models.contains(v)) {
                    session.model = value.into();
                }
            }
            session.keys = p["modelKeys"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            if self.spec.ticket.is_some() && !session.keys.contains(&session.model) {
                session.model = session.keys.first().ok_or("Coda 模型目录为空")?.clone();
            }
            let mut servers = serde_json::Map::new();
            for item in p["mcpServers"].as_array().into_iter().flatten() {
                let name = item["name"].as_str().ok_or("工具包缺少名称")?;
                let mut env = serde_json::Map::new();
                for var in item["env"].as_array().into_iter().flatten() {
                    env.insert(
                        var["name"].as_str().ok_or("工具包环境无效")?.to_owned(),
                        var["value"].clone(),
                    );
                }
                servers.insert(
                    name.to_owned(),
                    json!({"type":"stdio","command":item["command"],"args":item["args"],"env":env}),
                );
            }
            session.servers = Value::Object(servers);
            return Ok(Some(
                json!({"sessionId":key,"configOptions":session.options()}),
            ));
        }
        if method == "session/close" {
            if let Some(mut session) = self.sessions.remove(sid) {
                session.cancel(&self.out);
            }
            return Ok(Some(json!({})));
        }
        let s = self.sessions.get_mut(sid).ok_or("会话尚未载入")?;
        match method {
            "session/prompt" => {
                s.start(&self.spec, self.host.as_ref(), dir, sid, id, p)?;
                Ok(None)
            }
            "session/cancel" => {
                s.cancel(&self.out);
                Ok(None)
            }
            "session/set_config_option" => {
                let v = p["value"].as_str().ok_or("无效选项")?;
                match p["configId"].as_str() {
                    Some("model")
                        if (s.keys.is_empty() && models.contains(&v))
                            || s.keys.iter().any(|key| key == v) =>
                    {
                        s.model = v.into()
                    }
                    Some("reasoning_effort") if efforts.contains(&v) => s.effort = v.into(),
                    Some(crate::parts::planOptionId) if matches!(v, "default" | "plan") => {
                        s.plan = v == "plan";
                    }
                    Some("claudeChrome") if matches!(v, "default" | "on" | "off") => {
                        s.chrome = v.into();
                    }
                    _ => return Err("不支持的 Claude Code 配置"),
                }
                Ok(Some(json!({"configOptions":s.options()})))
            }
            _ => Err("不支持该 Claude Code 操作"),
        }
    }
}
pub(super) fn run(
    spec: LaunchSpec,
    host: Option<Host>,
    dir: Option<PathBuf>,
    rx: Receiver<String>,
    out: Output,
) {
    let mut bridge = Bridge {
        host,
        spec,
        dir,
        sessions: HashMap::new(),
        out,
    };
    loop {
        let mut active = false;
        for (sid, s) in &mut bridge.sessions {
            if let Some(turn) = s.turn.as_mut() {
                if let Some(result) = turn.poll(&bridge.out, sid) {
                    turn.lease.take();
                    turn.child.shutdown();
                    s.resume |= result.is_ok();
                    reply(&bridge.out, &turn.id, result);
                    s.turn = None;
                } else {
                    active = true
                }
            }
        }
        let line = if active {
            match rx.recv_timeout(Duration::from_millis(12)) {
                Ok(l) => l,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(_) => break,
            }
        } else {
            match rx.recv() {
                Ok(l) => l,
                Err(_) => break,
            }
        };
        if let Ok(req) = serde_json::from_str::<Value>(&line) {
            match bridge.request(&req) {
                Ok(None) => {}
                Ok(Some(value)) => reply(&bridge.out, &req["id"], Ok(value)),
                Err(reason) => reply(&bridge.out, &req["id"], Err(reason)),
            }
        }
    }
}
