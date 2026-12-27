//! `vendor=coda` 的接力请求：文件与 Git 面板，以及旧的 Coda 会话（externalKernelDesign §4.1、§7）。
//! Harness 已移除内置 Coda 内核，旧会话只能查看和整理，发消息、改权限一类的请求在 `dispatch` 里就拒绝。
use super::*;
use crate::{
    management::{self, WorkAction},
    request::RequestContext,
    routes::harnessGit,
};
use axum::http::Request;
use std::time::Duration;

/// 仍然受理的操作，其余都是旧版手机发给 Coda 内核的对话请求。
pub(super) fn supports(action: &str) -> bool {
    matches!(
        action,
        "gitStatus" | "gitDiff" | "gitBranches" | "files" | "gitStage" | "gitUnstage" | "gitDiscard" | "gitCommit"
            | "gitCheckout" | "list" | "snapshot" | "open" | "events" | "rename" | "archive" | "remove"
    )
}

pub(super) fn key(dir: &Path, file: &str) -> String {
    let value = format!("coda:{}\0{file}", dir.to_string_lossy());
    if cfg!(windows) {
        value.to_lowercase()
    } else {
        value
    }
}

fn context(routes: &ControlRoutes, caller: &Caller) -> RequestContext {
    RequestContext::withSource(caller.source.clone(), true, None, routes.locale.clone())
}

/// 助手的一轮按片段顺序拆成多行，正文、思考与工具保持生成时的先后；附件与错误跟在最后一行。
fn ordered(mut message: Value) -> Vec<Value> {
    let Some(parts) = message["parts"].as_array_mut().filter(|p| !p.is_empty()).map(std::mem::take) else {
        return vec![message];
    };
    if message["role"] != "assistant" {
        message["parts"] = Value::Array(parts);
        return vec![message];
    }
    let base = message["id"].as_str().unwrap_or_default().to_owned();
    let mut rows: Vec<Value> = vec![];
    for (index, part) in parts.into_iter().enumerate() {
        let id = part["id"].as_str().map_or_else(|| format!("{base}:{index}"), str::to_owned);
        let content = part["content"].as_str().unwrap_or_default();
        match part["type"].as_str() {
            Some("text") if content.is_empty() => {}
            Some("text") => rows.push(json!({"id":id,"role":"assistant","text":content})),
            Some("thinking") if content.trim().is_empty() => {}
            Some("thinking") => rows.push(json!({"id":id,"role":"assistant","text":"","parts":[{"type":"tool","tool":{
                "id":id,"name":"thinking","title":"思考","status":"success","detail":true,"loaded":true,
                "thinking":super::message::clip(content, 8000)}}]})),
            _ => rows.push(json!({"id":id,"role":"assistant","text":"","parts":[part]})),
        }
    }
    let rest: Vec<_> = ["attachments", "error"].into_iter()
        .filter(|key| !message[*key].is_null())
        .collect();
    if rows.is_empty() || !rest.is_empty() {
        message["id"] = json!(format!("{base}:end"));
        if !rows.is_empty() {
            message["content"] = json!("");
        }
        if let Some(fields) = message.as_object_mut() {
            fields.remove("entryId");
        }
        rows.push(message);
    }
    rows
}

async fn state(
    control: &Control,
    ctx: &RequestContext,
    dir: &str,
    file: &str,
) -> Result<Value, Fail> {
    let mut detail = management::handle(
        control.desktopHost.clone(),
        WorkAction::Get,
        ctx,
        json!({"directory":dir,"sessionFile":file}),
    )
    .await?;
    detail["sessionId"] = json!(file);
    detail["title"] = detail["name"].clone();
    detail["readOnly"] = json!(true);
    if let Some(messages) = detail["messages"].as_array_mut() {
        *messages = std::mem::take(messages).into_iter().flat_map(ordered).collect();
    }
    let usage = detail["contextUsage"].take();
    detail["contextUsage"] = json!({"used":usage["tokens"],"size":usage["contextWindow"]});
    if let Some(fields) = detail.as_object_mut() {
        fields.retain(|key, _| {
            matches!(
                key.as_str(),
                "historyId"
                    | "sessionId"
                    | "name"
                    | "title"
                    | "modelId"
                    | "readOnly"
                    | "messages"
                    | "running"
                    | "contextUsage"
                    | "thinkingLevel"
                    | "subAgents"
            )
        });
    }
    Ok(detail)
}

/// Git 写操作（HD-D13）与桌面「变更」页走同一入口，路径、修订标记、钩子信任门与工程占用都由它核对。
/// 设备授权与工程登记已在 `dispatch` 核实，这里以电脑主人的身份转交。
async fn gitWrite(control: &Control, caller: &Caller, req: &Command) -> Result<Out, Fail> {
    let (op, path) = match req.action.as_str() {
        "gitStage" => (harnessGit::Op::Stage, "stage"),
        "gitUnstage" => (harnessGit::Op::Unstage, "unstage"),
        "gitDiscard" => (harnessGit::Op::Discard, "discard"),
        "gitCommit" => (harnessGit::Op::Commit, "commit"),
        "gitCheckout" => (harnessGit::Op::Checkout, "checkout"),
        _ => return Err(bad()),
    };
    let mut body = req.input.as_object().cloned().ok_or_else(bad)?;
    body.insert("directory".into(), json!(req.directory));
    let owner = Caller {
        source: RequestSource::Local,
        localOwner: true,
        localClient: true,
        appPage: true,
        workspacePage: true,
        ..caller.clone()
    };
    let (parts, body) = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/harness/git/{path}"))
        .header("content-type", "application/json")
        .header("x-coda-lease", control.desktopHost.internalClient())
        .body(Body::from(Value::Object(body).to_string()))
        .map_err(|_| bad())?
        .into_parts();
    harnessGit::handle(op, control, &owner, &parts, body).await
}

async fn git(control: &Control, caller: &Caller, req: &Command) -> Result<Out, Fail> {
    let (op, query) = {
        let mut fields = url::form_urlencoded::Serializer::new(String::new());
        fields.append_pair("directory", &req.directory);
        let op = if req.action == "gitDiff" {
            fields.append_pair("path", req.input["path"].as_str().ok_or_else(bad)?);
            if let Some(old) = req.input["oldPath"].as_str() {
                fields.append_pair("oldPath", old);
            }
            if let Some(scope) = req.input["scope"].as_str() {
                fields.append_pair("scope", scope);
            }
            harnessGit::Op::Diff
        } else if req.action == "files" {
            harnessGit::Op::Files
        } else if req.action == "gitBranches" {
            harnessGit::Op::Branches
        } else {
            harnessGit::Op::Status
        };
        (op, fields.finish())
    };
    let (parts, body) = Request::builder()
        .uri(format!("/api/harness/git/status?{query}"))
        .body(Body::empty())
        .map_err(|_| bad())?
        .into_parts();
    harnessGit::handle(op, control, caller, &parts, body).await
}

/// 工程里的旧 Coda 会话，沿用桌面左栏规则：没有消息且未运行的不列出。
pub(super) async fn sessions(
    routes: &ControlRoutes,
    caller: &Caller,
    dir: &str,
) -> Result<Vec<Value>, Fail> {
    let control = &routes.control;
    let ctx = context(routes, caller);
    let data = management::handle(
        control.desktopHost.clone(),
        WorkAction::List,
        &ctx,
        json!({"directory":dir}),
    )
    .await?;
    let running: Vec<String> = control
        .desktopHost
        .activeRunsSnapshot()
        .into_iter()
        .filter(|run| !run.isBot && run.workspace == Path::new(dir))
        .map(|run| run.file)
        .collect();
    Ok(data
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let file = item["file"].as_str()?;
            let live = running
                .iter()
                .any(|f| f == file || f.ends_with(&format!("/{file}")));
            if item["messageCount"].as_u64().unwrap_or(0) == 0 && !live {
                return None;
            }
            Some(json!({"kernel":"coda","sessionId":file,"title":item["name"],
                "modified":item["modified"],"running":live,"attention":false,
                "archived":item["archived"] == true}))
        })
        .collect())
}

/// 会话管理（HD-D10），与桌面左栏相同：重命名、归档 / 恢复，以及删除会话文件。进行中的对话不能归档或删除。
async fn manage(control: &Control, ctx: &RequestContext, req: &Command) -> Result<Out, Fail> {
    let (dir, file) = (&req.directory, &req.sessionId);
    req.resource()?;
    let detail = state(control, ctx, dir, file).await?;
    let running = detail["running"] == true;
    let host = control.desktopHost.clone();
    match req.action.as_str() {
        "rename" => {
            let name = req.input["name"].as_str().ok_or_else(bad)?;
            management::handle(host, WorkAction::Rename, ctx,
                json!({"directory":dir,"sessionFile":file,"name":name})).await?;
        }
        "archive" => {
            let archived = req.input["archived"].as_bool().ok_or_else(bad)?;
            if archived && running {
                return Err(TurnError::busy("对话正在进行中，请等待结束后再归档").into());
            }
            management::handle(host, WorkAction::Archive, ctx,
                json!({"directory":dir,"sessionFile":file,"archived":archived})).await?;
        }
        _ => {
            if running {
                return Err(TurnError::busy("对话正在进行中，请等待结束后再删除").into());
            }
            let root = coda_core::path::canonicalizePath(Path::new(dir)).map_err(|_| bad())?;
            let path = root.join(".agent/sessions").join(file);
            let _guard = super::super::files::fsPath::writeLock(&[&path])?;
            super::super::files::fsPath::assertLease(&root, Some(control.desktopHost.internalClient()))?;
            std::fs::remove_file(&path).map_err(|_| TurnError::bad("移除历史对话失败"))?;
        }
    }
    Ok(Out::Data(json!({"ok":true})))
}

pub(super) async fn handle(
    routes: &ControlRoutes,
    caller: &Caller,
    client: &Client,
    req: &Command,
) -> Result<Out, Fail> {
    let control = &routes.control;
    let ctx = context(routes, caller);
    let dir = &req.directory;
    let file = &req.sessionId;
    let action = req.action.as_str();
    if matches!(action, "gitStatus" | "gitDiff" | "gitBranches" | "files") {
        return git(control, caller, req).await;
    }
    if action.starts_with("git") {
        return gitWrite(control, caller, req).await;
    }
    if action == "list" {
        let host = control.desktopHost.clone();
        let data = management::handle(host, WorkAction::List, &ctx, json!({"directory":dir})).await?;
        return Ok(Out::Data(json!({"sessions":data})));
    }
    if matches!(action, "rename" | "archive" | "remove") {
        return manage(control, &ctx, req).await;
    }
    req.resource()?;
    let detail = state(control, &ctx, dir, file).await?;
    if action == "events" {
        return subscribe(control, client, ctx, dir.clone(), file.clone(), detail);
    }
    Ok(Out::Data(detail))
}

fn subscribe(
    control: &Arc<Control>,
    client: &Client,
    ctx: RequestContext,
    dir: String,
    file: String,
    first: Value,
) -> Result<Out, Fail> {
    let stop = client.cancel.child_token();
    let onDrop = stop.clone();
    let (writer, response) = feed(&stop, move || onDrop.cancel());
    let source = Arc::downgrade(control);
    let client = client.clone();
    tokio::spawn(async move {
        let mut feed = SessionFeed::default();
        feed.update(&writer, first).await;
        loop {
            let running = feed.last["running"] == true;
            let delay = Duration::from_millis(if running { 700 } else { 2200 });
            tokio::select! { _=stop.cancelled()=>break,_=tokio::time::sleep(delay)=>() }
            let Some(control) = source.upgrade() else {
                break;
            };
            if !stillValid(&control, &client).await {
                break;
            }
            let Ok(next) = state(&control, &ctx, &dir, &file).await else {
                break;
            };
            feed.update(&writer, next).await;
        }
    });
    Ok(Out::Raw(response))
}
