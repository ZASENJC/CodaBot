//! 桌面 Codex 操作白名单。线程、连接、工作目录和权限只从宿主会话取用。

use super::super::mapper::{goalFrom, guardPrefix, innerCommand, lastStop, promptTitle, readableError, reviewInner};
use crate::parts::headline;
use super::*;
use crate::acp::api::{AcpGoal, AcpTaskKind};
use crate::action::{
    GoalStatus, KernelAction, KernelActionResult, KernelButton, KernelItem, KernelTone, ReviewTarget, ThreadList,
    actionText, nameLimit, proseLimit,
};

pub(super) enum NativeTurn {
    Review(Value),
    Compact,
    Shell(String),
}

impl NativeTurn {
    pub(super) fn params(&self, id: &str) -> (&'static str, Value) {
        match self {
            Self::Review(target) => ("review/start", json!({ "threadId": id, "delivery": "inline", "target": target })),
            Self::Compact => ("thread/compact/start", json!({ "threadId": id })),
            Self::Shell(command) => ("thread/shellCommand", json!({ "threadId": id, "command": command })),
        }
    }
}

fn invalid(message: &str) -> AcpError {
    AcpError::bad("ACP_SESSION_INVALID", message)
}

fn text(value: &str, limit: usize) -> Result<&str, AcpError> {
    actionText(value, limit, "请输入有效的 Codex 参数")
}

fn cursorOf(cursor: Option<&String>) -> Result<Option<&str>, AcpError> {
    cursor.map(|cursor| text(cursor, 2048)).transpose()
}

fn reviewTarget(target: &ReviewTarget) -> Result<Value, AcpError> {
    Ok(match target {
        ReviewTarget::UncommittedChanges => json!({ "type": "uncommittedChanges" }),
        ReviewTarget::BaseBranch { branch } => {
            let branch = text(branch, nameLimit)?;
            if branch.starts_with('-') || branch.contains(char::is_whitespace) {
                return Err(invalid("无效的基准分支"));
            }
            json!({ "type": "baseBranch", "branch": branch })
        }
        ReviewTarget::Commit { sha } => {
            if !(7..=64).contains(&sha.len()) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(invalid("请输入提交的 SHA"));
            }
            json!({ "type": "commit", "sha": sha, "title": null })
        }
        ReviewTarget::Custom { instructions } => {
            json!({ "type": "custom", "instructions": text(instructions, proseLimit)? })
        }
    })
}

pub(super) async fn request(conn: &AcpConnection, method: &str, params: Value) -> Result<Value, AcpError> {
    conn.request(method, params, Some(rpcTimeout)).await.map_err(|err| {
        if err.code == -32601 {
            AcpError::unsupported(format!("本机 Codex 不支持 {method}，请检查 CLI 版本"))
        } else {
            mapRpcError("CODEX_ACTION_FAILED", err)
        }
    })
}

fn items(v: &Value) -> impl DoubleEndedIterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn word(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|text| !text.is_empty())
}

fn cursorFrom(result: &Value) -> Option<String> {
    word(&result["nextCursor"]).map(str::to_owned)
}

fn matchesDir(item: &Value, dir: &str) -> bool {
    item["cwd"].as_str().is_some_and(|s| pathsEqual(s, dir))
}

fn badge(row: &mut KernelItem, label: impl Into<String>, tone: Option<KernelTone>) {
    row.badge = Some(label.into());
    row.tone = tone;
}

pub(super) fn turnSettings(id: &str, model: &str, preset: &str, effort: &str, mode: Option<&str>) -> Value {
    let mut settings = json!({ "threadId": id, "model": model });
    if preset != nativePreset {
        let (_, sandbox) = applyApprovalPolicy(&mut settings, preset);
        settings["sandboxPolicy"] = sandbox;
    }
    let effort = (!effort.is_empty()).then(|| normalizeEffortForCodex(effort));
    if let Some(mode) = mode {
        // 协作模式覆盖顶层模型和强度，null 让 CLI 选择内置模式指令。
        settings["collaborationMode"] = json!({
            "mode": mode,
            "settings": { "model": model, "reasoning_effort": effort, "developer_instructions": null },
        });
    } else if let Some(effort) = effort {
        settings["effort"] = json!(effort);
    }
    settings
}

/// 当前工程里主人自己的线程，去掉子代理与重复项。
fn workspaceThreads(list: &Value, dir: &str) -> Vec<KernelItem> {
    let mut seen = HashSet::new();
    items(&list["data"])
        .filter(|thread| matchesDir(thread, dir))
        .filter(|thread| !thread["parentThreadId"].is_string() && !thread["agentRole"].is_string())
        .filter_map(|thread| {
            let id = word(&thread["id"]).filter(|id| seen.insert(id.to_string()))?;
            let title = threadTitle(thread, None);
            let mut row = KernelItem::new(title.unwrap_or_else(|| "没有标题的对话".to_owned()));
            row.id = Some(id.to_owned());
            row.at = thread["updatedAt"].as_u64().map(|secs| secs * 1000);
            if thread["status"]["type"] == "active" {
                badge(&mut row, "进行中", Some(KernelTone::Active));
            }
            Some(row)
        })
        .collect()
}

fn hookEvent(name: &str) -> &str {
    match name {
        "preModelRequest" => "请求模型前",
        "postModelRequest" => "请求模型后",
        "preToolUse" => "调用工具前",
        "permissionRequest" => "申请授权时",
        "postToolUse" => "调用工具后",
        "preCompact" => "压缩前",
        "postCompact" => "压缩后",
        "sessionStart" => "会话开始",
        "sessionEnd" => "会话结束",
        "userPromptSubmit" => "发送消息时",
        "subagentStart" => "子代理开始",
        "subagentStop" => "子代理结束",
        "stop" => "回合结束",
        "interrupt" => "停止时",
        other => other,
    }
}

fn hookRow(hook: &Value, dir: &str) -> Option<KernelItem> {
    let (key, hash) = (word(&hook["key"])?, hook["currentHash"].as_str().unwrap_or_default());
    let event = hook["eventName"].as_str().unwrap_or_default();
    let mut row = KernelItem::new(match word(&hook["matcher"]) {
        Some(matcher) => format!("{} · {matcher}", hookEvent(event)),
        None => hookEvent(event).to_owned(),
    });
    let source = hook["sourcePath"].as_str().unwrap_or_default();
    let short = Path::new(source).strip_prefix(dir).map_or_else(|_| source.to_owned(), |rel| rel.display().to_string());
    let command = word(&hook["command"]).or_else(|| word(&hook["statusMessage"]));
    row.detail = Some(command.map_or_else(|| short.clone(), |command| format!("{command}（{short}）")));
    // 信任的是这一刻看到的内容，内容变了要重新确认。
    let id = format!("{hash}|{key}");
    row.id = Some(id.clone());
    if hook["isManaged"] == true {
        badge(&mut row, "由管理员配置", None);
        return Some(row);
    }
    let trusted = matches!(hook["trustStatus"].as_str(), Some("trusted" | "managed"));
    let enabled = hook["enabled"] == true;
    match (trusted, enabled) {
        (false, _) => {
            let label = if hook["trustStatus"] == "modified" { "内容已变，未信任" } else { "未信任，不会执行" };
            badge(&mut row, label, Some(KernelTone::Danger));
            let action = KernelAction::SetHook { id: id.clone(), trusted: Some(true), enabled: None };
            row.buttons.push(KernelButton::new("信任", action).asking(match command {
                Some(command) => format!("信任后，Codex 会在对应时机自动执行：{command}"),
                None => "信任后，Codex 会在对应时机自动执行这个钩子".to_owned(),
            }));
        }
        (true, true) => badge(&mut row, "已启用", Some(KernelTone::Active)),
        (true, false) => badge(&mut row, "已停用", None),
    }
    if trusted {
        let action = KernelAction::SetHook { id, trusted: None, enabled: Some(!enabled) };
        row.buttons.push(KernelButton::new(if enabled { "停用" } else { "启用" }, action));
    }
    Some(row)
}

fn mcpRow(server: &Value) -> Option<KernelItem> {
    let name = word(&server["name"])?;
    let mut row = KernelItem::new(super::super::mapper::serverLabel(name));
    let tools = server["tools"].as_object().map_or(0, serde_json::Map::len);
    let error = word(&server["toolsError"]).map(readableError);
    let state = server["runtimeStatus"].as_str().unwrap_or_default();
    let login = state == "authenticationRequired" || server["authStatus"] == "notLoggedIn";
    match state {
        "disabled" => badge(&mut row, "已停用", None),
        _ if login => badge(&mut row, "需要登录", Some(KernelTone::Danger)),
        "failed" => badge(&mut row, "启动失败", Some(KernelTone::Danger)),
        "starting" => badge(&mut row, "正在启动", None),
        _ if error.is_some() => badge(&mut row, "没有取到工具", Some(KernelTone::Danger)),
        "connected" => badge(&mut row, format!("{tools} 个工具"), Some(KernelTone::Active)),
        _ if tools > 0 => badge(&mut row, format!("{tools} 个工具"), Some(KernelTone::Active)),
        _ => badge(&mut row, "未启动", None),
    }
    row.detail = error.or_else(|| {
        let mut names: Vec<&str> = server["tools"].as_object()?.keys().map(String::as_str).collect();
        names.sort_unstable();
        (!names.is_empty()).then(|| names.join("、"))
    });
    if login {
        row.buttons.push(KernelButton::new("登录", KernelAction::McpLogin { name: name.to_owned() }));
    }
    Some(row)
}

fn skillRow(skill: &Value) -> Option<KernelItem> {
    let path = word(&skill["path"])?;
    let mut row = KernelItem::new(word(&skill["name"])?);
    row.id = Some(path.to_owned());
    row.detail = word(&skill["shortDescription"]).or_else(|| word(&skill["description"])).map(headline);
    let from = match skill["scope"].as_str() {
        _ if skill["pluginId"].is_string() => "插件",
        Some("repo") => "工程",
        Some("system" | "admin") => "系统",
        _ => "个人",
    };
    let enabled = skill["enabled"] != false;
    badge(&mut row, if enabled { from.to_owned() } else { format!("{from} · 已停用") }, enabled.then_some(KernelTone::Active));
    let action = KernelAction::SetSkill { id: path.to_owned(), enabled: !enabled };
    row.buttons.push(KernelButton::new(if enabled { "停用" } else { "启用" }, action));
    Some(row)
}

fn pluginRow(plugin: &Value, market: &str) -> Option<KernelItem> {
    let id = word(&plugin["id"])?;
    let face = &plugin["interface"];
    let label = word(&face["displayName"]).or_else(|| word(&plugin["name"]))?;
    let mut row = KernelItem::new(label);
    row.id = Some(id.to_owned());
    row.detail = Some(word(&face["shortDescription"]).map_or_else(|| market.to_owned(), |about| format!("{about}（{market}）")));
    if plugin["installed"] == true {
        let on = plugin["enabled"] != false;
        badge(&mut row, if on { "已安装" } else { "已安装，未启用" }, on.then_some(KernelTone::Active));
        row.buttons.push(
            KernelButton::new("卸载", KernelAction::RemovePlugin { id: id.to_owned() }).asking(format!("卸载插件「{label}」？")).dangerous(),
        );
    } else if plugin["installPolicy"] == "NOT_AVAILABLE" || plugin["availability"] == "DISABLED_BY_ADMIN" {
        badge(&mut row, "不能安装", None);
    } else {
        row.buttons.push(
            KernelButton::new("安装", KernelAction::InstallPlugin { id: id.to_owned() })
                .asking(format!("安装插件「{label}」？它带来的技能、钩子和 MCP 服务会用于本机所有 Codex 对话")),
        );
    }
    Some(row)
}

fn marketRow(market: &Value) -> Option<KernelItem> {
    let name = word(&market["name"])?;
    // 只有主人自己添加的市场才在本机有目录。
    let path = word(&market["path"])?;
    let mut row = KernelItem::new(name);
    row.detail = Some(path.to_owned());
    badge(&mut row, "插件市场", None);
    row.buttons = vec![
        KernelButton::new("更新", KernelAction::UpdateMarketplace { name: name.to_owned() }),
        KernelButton::new("移除", KernelAction::RemoveMarketplace { name: name.to_owned() })
            .asking(format!("移除插件市场「{name}」？已安装的插件不受影响"))
            .dangerous(),
    ];
    Some(row)
}

/// `first`：审查的内部回合排在它前面，回退时要一起去掉。
fn turnRow(turn: &Value, first: Option<&str>, at: usize, latest: &str) -> Option<KernelItem> {
    let id = word(&turn["id"])?;
    let entries = || items(&turn["items"]);
    let asked = entries()
        .find(|item| item["type"] == "userMessage")
        .and_then(|item| items(&item["content"]).find_map(|part| word(&part["text"])));
    let shell = || {
        entries()
            .find(|item| item["type"] == "commandExecution" && item["source"] == "userShell")
            .map(|item| format!("! {}", innerCommand(item["command"].as_str().unwrap_or_default())))
    };
    let review = || entries().any(|item| item["type"] == "enteredReviewMode").then(|| "代码审查".to_owned());
    let name = asked.and_then(promptTitle).or_else(shell).or_else(review);
    let mut row = KernelItem::new(name.unwrap_or_else(|| "继续执行".to_owned()));
    row.id = Some(id.to_owned());
    row.detail = Some(format!("第 {} 回合", at + 1));
    row.at = turn["startedAt"].as_u64().map(|secs| secs * 1000);
    if turn["status"] == "failed" {
        badge(&mut row, "失败", Some(KernelTone::Danger));
    }
    row.buttons = vec![
        KernelButton::new("从这里分出新对话", KernelAction::Branch { at: id.to_owned() }),
        KernelButton::new("回退到这之前", KernelAction::Revert { before: first.unwrap_or(id).to_owned(), latest: latest.to_owned() })
            .asking("这一回合和之后的对话会从会话里去掉，已经改过的文件不会还原")
            .dangerous(),
    ];
    Some(row)
}

impl CodexHub {
    pub(super) fn updateGoal(&self, sid: &str, conn: &Arc<AcpConnection>, goal: &Value) -> Option<AcpGoal> {
        let goal = goalFrom(goal);
        {
            let mut sessions = self.sessions.lock();
            let sess = sessions.get_mut(sid)?;
            if !sess.conn.as_ref().is_some_and(|active| Arc::ptr_eq(active, conn)) {
                return goal;
            }
            if sess.goal == goal {
                return goal;
            }
            sess.goal.clone_from(&goal);
        }
        self.broadcast(AcpStreamEvent::Goal { sessionId: sid.to_owned(), goal: goal.clone() });
        goal
    }

    pub(super) async fn pauseGoal(&self, sid: &str, origin: &str) -> Result<(), AcpError> {
        let binding = self
            .sessions
            .lock()
            .get(sid)
            .filter(|s| s.goalActive())
            .and_then(|s| Some((s.conn.clone()?, s.threadId.clone()?)));
        if let Some((conn, id)) = binding
            && !conn.isClosed()
        {
            let change = json!({ "threadId": id, "origin": origin, "status": "paused" });
            let result = request(&conn, "thread/goal/set", change).await?;
            self.updateGoal(sid, &conn, &result["goal"]);
        }
        Ok(())
    }

    /// 备好能直接操作的线程：草稿在这里建立，断开过的重新接上。调用方持有会话的载入锁。
    pub(super) async fn ensureThread(self: &Arc<Self>, sid: &str) -> Result<(Arc<AcpConnection>, String), AcpError> {
        let (directory, modelValue) = {
            let sessions = self.sessions.lock();
            let sess = sessions
                .get(sid)
                .ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "未找到该 Codex 会话"))?;
            if sess.writerBusy {
                return Err(AcpError::conflict("ACP_OPEN_FAILED", "请先重新连接被占用的 Codex 会话"));
            }
            (sess.directory.clone(), sess.modelValue.clone())
        };
        let (route, modelId) = decodeModelValue(&modelValue)
            .ok_or_else(|| AcpError::bad("ACP_CONFIG_FAILED", "请先选择一个可用的模型"))?;
        let lane = if isCodaRoute(&route) { Lane::Coda } else { Lane::Native };
        let conn = self.modelConnection(sid, lane, &directory, &modelId).await?;
        let id = self.bindThread(sid, &conn, lane, &modelId).await?;
        Ok((conn, id))
    }

    pub async fn action(self: &Arc<Self>, sid: &str, action: KernelAction) -> Result<KernelActionResult, AcpError> {
        use KernelAction as A;
        let busy = || AcpError::conflict("ACP_TURN_RUNNING", "请等待当前回合结束");
        let native = match &action {
            A::Review { target } => Some((NativeTurn::Review(reviewTarget(target)?), "代码审查".to_owned())),
            A::Compact => Some((NativeTurn::Compact, "压缩上下文".to_owned())),
            A::Shell { command } => {
                // 这样跑的命令不进沙箱。
                if self.stepAccess(sid) == Some(StepAccess::ReadOnly) {
                    return Err(AcpError::conflict("ACP_PERMISSION_FIXED", "这个会话由工作流设为只读，不能直接运行命令"));
                }
                let command = text(command, proseLimit)?;
                if self.sessions.lock().get(sid).is_some_and(|sess| sess.running && sess.activeTurnId.is_some()) {
                    let (conn, id) = self.liveThread(sid)?;
                    request(&conn, "thread/shellCommand", json!({ "threadId": id, "command": command })).await?;
                    return Ok(KernelActionResult::default());
                }
                Some((NativeTurn::Shell(command.to_owned()), format!("! {command}")))
            }
            _ => None,
        };
        if let Some((turn, text)) = native {
            let req = AcpPromptRequest { text, ..Default::default() };
            self.startTurn(sid, req, Some(turn)).await?;
            return Ok(KernelActionResult::default());
        }
        match &action {
            A::Plan { active } => {
                let value = if *active { "plan" } else { "default" }.to_owned();
                let change = AcpSetConfigRequest { configId: "collaborationMode".to_owned(), value, forNewSessions: false };
                self.setConfigOption(sid, change).await?;
                return Ok(KernelActionResult::default());
            }
            A::Branch { at } => {
                let forked = self.forkSession(sid, Some(text(at, nameLimit)?)).await?;
                return Ok(KernelActionResult { sessionId: Some(forked.sessionId), ..Default::default() });
            }
            A::StopJob { id } => return self.stopTask(sid, text(id, nameLimit)?).await,
            _ => {}
        }

        let lock = self.sessionLoadLocks.get(sid);
        let _guard = lock.try_lock().map_err(|_| AcpError::conflict("ACP_TURN_RUNNING", "会话正在加载或关闭"))?;
        let (dir, tid, working, goalActive) = {
            let sessions = self.sessions.lock();
            let sess = sessions
                .get(sid)
                .ok_or_else(|| AcpError::notFound("ACP_SESSION_NOT_FOUND", "请重新打开 Codex 会话"))?;
            (sess.directory.clone(), sess.threadId.clone(), sess.running || sess.starting, sess.goalActive())
        };
        if goalActive && matches!(action, A::Revert { .. }) {
            return Err(AcpError::conflict("ACP_TURN_RUNNING", "请先暂停当前目标再回退"));
        }
        let needsIdle = matches!(
            action,
            A::Archive | A::Revert { .. } | A::SetGoal { .. } | A::ChangeGoal { status: GoalStatus::Active }
        );
        if working && needsIdle {
            return Err(busy());
        }
        match action {
            A::Rename { name } => {
                let name = text(&name, nameLimit)?.to_owned();
                // 草稿还没有线程，名字在线程建立时写入。
                if tid.is_some() {
                    let (conn, id) = self.ensureThread(sid).await?;
                    request(&conn, "thread/name/set", json!({ "threadId": id, "name": name })).await?;
                }
                if let Some(sess) = self.sessions.lock().get_mut(sid) {
                    sess.title.clone_from(&name);
                    sess.named = tid.is_none();
                }
                self.announceTitle(sid, name);
                Ok(KernelActionResult::default())
            }
            A::Goal => {
                if tid.is_none() {
                    return Ok(KernelActionResult::default());
                }
                let (conn, id) = self.ensureThread(sid).await?;
                let result = request(&conn, "thread/goal/get", json!({ "threadId": id })).await?;
                let goal = self.updateGoal(sid, &conn, &result["goal"]);
                Ok(KernelActionResult { goal, ..Default::default() })
            }
            A::ClearGoal => {
                let (conn, id) = self.ensureThread(sid).await?;
                request(&conn, "thread/goal/clear", json!({ "threadId": id, "origin": "user" })).await?;
                self.updateGoal(sid, &conn, &Value::Null);
                Ok(KernelActionResult::default())
            }
            A::SetGoal { objective, budget } => {
                let mut change = json!({ "objective": text(&objective, proseLimit)?, "status": "active" });
                if let Some(limit) = budget {
                    if limit == 0 || limit > 9_007_199_254_740_991 {
                        return Err(invalid("目标预算须为正整数"));
                    }
                    change["tokenBudget"] = json!(limit);
                }
                self.changeGoal(sid, change, promptTitle(&objective)).await
            }
            A::ChangeGoal { status } => {
                let status = match status {
                    GoalStatus::Paused => "paused",
                    GoalStatus::Active => "active",
                    GoalStatus::Complete => "complete",
                };
                self.changeGoal(sid, json!({ "status": status }), None).await
            }
            A::Archive if tid.is_none() => Err(invalid("请先发送一条消息")),
            A::Archive => {
                let (conn, id) = self.ensureThread(sid).await?;
                self.pauseGoal(sid, "user").await?;
                request(&conn, "thread/archive", json!({ "threadId": id })).await?;
                self.threadToSession.lock().remove(&id);
                let removed = self.sessions.lock().remove(sid);
                if let Some(sess) = removed {
                    self.revokeGrant(sess.toolkitGrant.as_deref());
                }
                self.cancelPending(|owner, _| owner == sid);
                Ok(KernelActionResult::default())
            }
            A::Turns | A::Revert { .. } if tid.is_none() => Ok(KernelActionResult::items(Vec::new())),
            A::Turns => {
                let (_, thread) = self.readThread(sid, &dir).await?;
                let turns: Vec<_> = items(&thread["turns"]).collect();
                let latest = turns.last().and_then(|turn| turn["id"].as_str()).unwrap_or_default().to_owned();
                let (mut rows, mut inner) = (Vec::new(), None);
                for (at, turn) in turns.iter().enumerate() {
                    if reviewInner(turn, turns.get(at + 1).copied()) {
                        inner = turn["id"].as_str();
                    } else {
                        rows.extend(turnRow(turn, inner.take(), rows.len(), &latest));
                    }
                }
                rows.reverse();
                // 旧格式的会话 Codex 不支持回退，只能从某一轮另开一份。
                let legacy = thread["historyMode"] == "legacy";
                if legacy {
                    for row in &mut rows {
                        row.buttons.retain(|button| !matches!(button.action, A::Revert { .. }));
                    }
                }
                Ok(KernelActionResult {
                    items: Some(rows),
                    latest: Some(latest),
                    legacy,
                    ..Default::default()
                })
            }
            A::Revert { before, latest } => self.revert(sid, &dir, &before, &latest).await,
            A::AgentMessages { id } => {
                let id = text(&id, nameLimit)?;
                if self.agentName(sid, id).is_none() {
                    return Err(invalid("没有找到这个子代理"));
                }
                let (conn, _) = self.ensureThread(sid).await?;
                let found = request(&conn, "thread/read", json!({ "threadId": id, "includeTurns": true })).await?;
                let turns = found["thread"]["turns"].as_array().map(Vec::as_slice).unwrap_or_default();
                Ok(KernelActionResult { messages: Some(replayTurns(turns)), ..Default::default() })
            }
            A::Jobs { cursor } => self.jobs(sid, tid.is_some(), cursorOf(cursor.as_ref())?).await,
            A::Overrule { id } => {
                // 页面交来的是那条提示的编号。
                let review = id.strip_prefix(guardPrefix).unwrap_or(&id);
                let event = self.sessions.lock().get(sid).and_then(|sess| sess.denied.get(review).cloned());
                let event = event.ok_or_else(|| invalid("这条审核记录已失效"))?;
                let (conn, thread) = self.ensureThread(sid).await?;
                request(&conn, "thread/approveGuardianDeniedAction", json!({ "threadId": thread, "event": event })).await?;
                self.overruled(sid, review);
                Ok(KernelActionResult::note("已放行这一步，让它再试一次即可"))
            }
            A::JobOutput { .. } | A::Command { .. } => Err(AcpError::unsupported("Codex 没有这个操作")),
            A::Review { .. } | A::Compact | A::Shell { .. } | A::Plan { .. } | A::Branch { .. } | A::StopJob { .. } => {
                Ok(KernelActionResult::default())
            }
            action => {
                let conn = self.ensureConnection(Lane::Native, Some(&dir)).await?;
                self.projectAction(&conn, &dir, tid.as_deref(), action).await
            }
        }
    }

    /// 已经接上的线程；没有就报错，不去新建或重连。
    fn liveThread(&self, sid: &str) -> Result<(Arc<AcpConnection>, String), AcpError> {
        let sessions = self.sessions.lock();
        let bound = sessions.get(sid).and_then(|sess| Some((sess.conn.clone()?, sess.threadId.clone()?)));
        bound
            .filter(|(conn, _)| !conn.isClosed())
            .ok_or_else(|| AcpError::unavailable("ACP_DISCONNECTED", "Codex 已断开，请重新打开会话"))
    }

    /// 在首个回合开始前同步给列表和已打开的详情。后到的原生名字仍能替换这个摘要。
    pub(super) fn seedTitle(&self, sid: &str, make: impl FnOnce() -> Option<String>) {
        if let Some(sess) = self.sessions.lock().get_mut(sid).filter(|s| s.title.is_empty())
            && let Some(title) = make()
        {
            sess.title.clone_from(&title);
            self.announceTitle(sid, title);
        }
    }

    pub(super) fn announceTitle(&self, sid: &str, title: String) {
        self.broadcast(AcpStreamEvent::SessionUpdated {
            sessionId: sid.to_owned(),
            title: Some(title),
            configOptions: None,
            commands: None,
            running: None,
            usage: None,
            contextUsage: None,
            plan: None,
            focus: None,
            background: None,
            router: None,
            browserSessionId: None,
        });
    }

    async fn changeGoal(self: &Arc<Self>, sid: &str, mut change: Value, title: Option<String>) -> Result<KernelActionResult, AcpError> {
        let starting = change["status"] == "active";
        if starting && !self.streams.hasPage() {
            return Err(AcpError::conflict("ACP_DISCONNECTED", "请等到会话事件流连接后再启动目标"));
        }
        let (conn, id) = self.ensureThread(sid).await?;
        if starting {
            let settings = {
                let sessions = self.sessions.lock();
                let sess = sessions.get(sid).ok_or_else(|| invalid("该 Codex 会话已关闭"))?;
                let (_, model) = decodeModelValue(&sess.modelValue).ok_or_else(|| invalid("请先选择模型"))?;
                turnSettings(&id, &model, &sess.preset, &sess.effortValue, sess.collaborationMode)
            };
            request(&conn, "thread/settings/update", settings).await?;
        }
        change["threadId"] = json!(id);
        change["origin"] = json!("user");
        let result = request(&conn, "thread/goal/set", change).await?;
        if starting {
            self.seedTitle(sid, || title);
        }
        let goal = self.updateGoal(sid, &conn, &result["goal"]);
        if goal.as_ref().is_some_and(|goal| goal.status == "active") && !self.streams.hasPage() {
            self.pauseGoal(sid, "automatic").await?;
            return Err(AcpError::conflict("ACP_DISCONNECTED", "界面已断开，目标已暂停"));
        }
        Ok(KernelActionResult { goal, ..Default::default() })
    }

    /// 读取线程全部回合，并核对它属于当前工程。
    async fn readThread(self: &Arc<Self>, sid: &str, dir: &str) -> Result<(Arc<AcpConnection>, Value), AcpError> {
        let (conn, id) = self.ensureThread(sid).await?;
        let mut snapshot = request(&conn, "thread/read", json!({ "threadId": id, "includeTurns": true })).await?;
        let thread = snapshot["thread"].take();
        if !matchesDir(&thread, dir) || thread["id"] != id.as_str() {
            return Err(invalid("线程与工程不匹配"));
        }
        Ok((conn, thread))
    }

    async fn revert(self: &Arc<Self>, sid: &str, dir: &str, before: &str, expected: &str) -> Result<KernelActionResult, AcpError> {
        let (conn, thread) = self.readThread(sid, dir).await?;
        let turns = thread["turns"].as_array().ok_or_else(|| invalid("无法取得回合记录"))?;
        let latest = turns.last().and_then(|turn| turn["id"].as_str()).unwrap_or_default();
        if latest != expected
            || latest.is_empty()
            || thread["status"]["type"] == "active"
            || turns.iter().any(|turn| turn["status"] == "inProgress")
        {
            return Err(AcpError::conflict("ACP_TURN_RUNNING", "会话已变化，请刷新回合记录"));
        }
        let cut = turns.iter().position(|turn| turn["id"] == before).ok_or_else(|| invalid("未找到该回合"))?;
        let params = json!({ "threadId": thread["id"], "beforeTurnId": before });
        match conn.request("thread/revert", params, Some(rpcTimeout)).await {
            Err(e) if e.code == -32601 => {
                let params = json!({ "threadId": thread["id"], "numTurns": turns.len() - cut });
                request(&conn, "thread/rollback", params).await?;
            }
            Err(e) => return Err(mapRpcError("CODEX_ACTION_FAILED", e)),
            Ok(_) => {}
        }
        let messages = replayTurns(&turns[..cut]);
        if let Some(sess) = self.sessions.lock().get_mut(sid) {
            sess.messages = messages;
            sess.stopReason = lastStop(&turns[..cut]);
            sess.plan.clear();
            sess.focus = None;
            sess.usage = None;
            sess.contextUsage = None;
            sess.updatedAt = unixSecToRfc3339(nowSecs());
        }
        Ok(KernelActionResult::default())
    }

    /// 还在跑的子代理与后台命令。
    async fn jobs(self: &Arc<Self>, sid: &str, bound: bool, cursor: Option<&str>) -> Result<KernelActionResult, AcpError> {
        let open: Vec<_> = {
            let sessions = self.sessions.lock();
            let tasks = sessions.get(sid).into_iter().flat_map(|sess| &sess.tasks);
            tasks.filter(|task| task.kind == AcpTaskKind::Agent && task.status.open()).cloned().collect()
        };
        let stop = |id: &str| KernelButton::new("停止", KernelAction::StopJob { id: id.to_owned() }).dangerous();
        let mut rows = Vec::new();
        for task in open.into_iter().filter(|_| cursor.is_none()) {
            let mut row = KernelItem::new(if task.title.is_empty() { "子代理" } else { &task.title });
            row.detail = task.activity;
            row.at = task.startedAt;
            badge(&mut row, "子代理", Some(KernelTone::Active));
            row.buttons.push(stop(&task.id));
            row.id = Some(task.id);
            rows.push(row);
        }
        if !bound {
            return Ok(KernelActionResult::items(rows));
        }
        let (conn, id) = self.ensureThread(sid).await?;
        let result = request(&conn, "thread/backgroundTerminals/list", json!({ "threadId": id, "cursor": cursor })).await?;
        for terminal in items(&result["data"]) {
            let Some(id) = word(&terminal["itemId"]).or_else(|| word(&terminal["processId"])) else { continue };
            let mut row = KernelItem::new(headline(&innerCommand(terminal["command"].as_str().unwrap_or_default())));
            row.detail = word(&terminal["cwd"]).map(str::to_owned);
            badge(&mut row, "后台命令", Some(KernelTone::Active));
            row.id = Some(id.to_owned());
            row.buttons.push(stop(id));
            rows.push(row);
        }
        Ok(KernelActionResult { items: Some(rows), nextCursor: cursorFrom(&result), ..Default::default() })
    }

    async fn stopTask(self: &Arc<Self>, sid: &str, id: &str) -> Result<KernelActionResult, AcpError> {
        let (conn, thread) = self.liveThread(sid)?;
        let turn = self.sessions.lock().get(sid).and_then(|sess| sess.agents.get(id).map(|agent| agent.turnId.clone()));
        if let Some(turn) = turn {
            let turn = turn.ok_or_else(|| AcpError::conflict("ACP_TURN_RUNNING", "这个子代理已经停下"))?;
            self.cancelPending(|_, asker| asker == id);
            self.stopThread(&conn, sid, id, &turn).await;
            return Ok(KernelActionResult::default());
        }
        let mut cursor: Option<String> = None;
        loop {
            let params = json!({ "threadId": thread, "cursor": cursor });
            let page = request(&conn, "thread/backgroundTerminals/list", params).await?;
            let found = items(&page["data"]).find(|entry| entry["itemId"] == id || entry["processId"] == id);
            if let Some(process) = found.and_then(|entry| word(&entry["processId"])) {
                let params = json!({ "threadId": thread, "processId": process });
                request(&conn, "thread/backgroundTerminals/terminate", params).await?;
                break;
            }
            cursor = cursorFrom(&page);
            if cursor.is_none() {
                break;
            }
        }
        // 列表里没有的已经自己结束了。
        self.closeTask(sid, id);
        Ok(KernelActionResult::default())
    }

    /// 只读列表与工程级设置，都走本机 Codex 自己的连接。
    async fn projectAction(
        self: &Arc<Self>,
        conn: &Arc<AcpConnection>,
        dir: &str,
        thread: Option<&str>,
        action: KernelAction,
    ) -> Result<KernelActionResult, AcpError> {
        use KernelAction as A;
        let rows = match action {
            A::Threads { list, query, cursor } => {
                let archived = list == ThreadList::Archived;
                let mut filter = json!({ "archived": archived, "modelProviders": [], "sortKey": "updated_at", "limit": 50 });
                if let Some(cursor) = cursorOf(cursor.as_ref())? {
                    filter["cursor"] = json!(cursor);
                }
                if let Some(query) = query {
                    filter["searchTerm"] = json!(text(&query, nameLimit)?);
                }
                let (mut rows, nextCursor) = self.projectThreads(conn, dir, filter).await?;
                rows.retain(|row| row.id.as_ref().is_none_or(|id| self.steps.get(id).is_none()));
                if archived {
                    for row in &mut rows {
                        let Some(id) = row.id.clone() else { continue };
                        row.badge = None;
                        row.buttons = vec![
                            KernelButton::new("恢复", A::Restore { threadId: id.clone() }),
                            KernelButton::new("删除", A::Remove { threadId: id })
                                .asking(format!("永久删除「{}」？删除后不能恢复", row.name))
                                .dangerous(),
                        ];
                    }
                } else {
                    let hidden = self.hiddenSessions.lock().clone();
                    rows.retain(|row| row.id.as_ref().is_none_or(|id| !hidden.contains(id)));
                    let aliases = self.threadToSession.lock();
                    for row in &mut rows {
                        row.open = row.id.as_ref().map(|id| aliases.get(id).unwrap_or(id).clone());
                    }
                }
                return Ok(KernelActionResult { items: Some(rows), nextCursor, ..Default::default() });
            }
            A::Restore { threadId } => {
                self.requireArchived(conn, dir, &threadId).await?;
                request(conn, "thread/unarchive", json!({ "threadId": threadId })).await?;
                self.listInHarness(&[&threadId], true);
                return Ok(KernelActionResult::default());
            }
            A::Remove { threadId } => {
                self.requireArchived(conn, dir, &threadId).await?;
                request(conn, "thread/delete", json!({ "threadId": threadId })).await?;
                return Ok(KernelActionResult::default());
            }
            A::Skills => {
                let result = request(conn, "skills/list", json!({ "cwds": [dir], "forceReload": true })).await?;
                items(&result["data"])
                    .filter(|entry| matchesDir(entry, dir))
                    .flat_map(|entry| items(&entry["skills"]).filter_map(skillRow).chain(items(&entry["errors"]).map(brokenRow)))
                    .collect()
            }
            A::SetSkill { id, enabled } => {
                let result = request(conn, "skills/list", json!({ "cwds": [dir] })).await?;
                let known = items(&result["data"])
                    .filter(|entry| matchesDir(entry, dir))
                    .flat_map(|entry| items(&entry["skills"]))
                    .any(|skill| skill["path"] == id.as_str());
                if !known {
                    return Err(invalid("没有找到这个技能"));
                }
                request(conn, "skills/config/write", json!({ "path": id, "enabled": enabled })).await?;
                return Ok(KernelActionResult::default());
            }
            A::Plugins => {
                let result = request(conn, "plugin/list", json!({ "cwds": [dir] })).await?;
                let (mut installed, mut others, mut markets) = (Vec::new(), Vec::new(), Vec::new());
                for market in items(&result["marketplaces"]) {
                    markets.extend(marketRow(market));
                    let name = market["name"].as_str().unwrap_or_default();
                    for plugin in items(&market["plugins"]) {
                        let rows = if plugin["installed"] == true { &mut installed } else { &mut others };
                        rows.extend(pluginRow(plugin, name));
                    }
                }
                installed.extend(others);
                installed.extend(markets);
                installed.extend(items(&result["marketplaceLoadErrors"]).map(brokenRow));
                installed
            }
            A::InstallPlugin { id } => {
                let result = request(conn, "plugin/list", json!({ "cwds": [dir] })).await?;
                let found = items(&result["marketplaces"])
                    .find_map(|market| Some((market, items(&market["plugins"]).find(|plugin| plugin["id"] == id.as_str())?)));
                let (market, plugin) = found.ok_or_else(|| invalid("没有找到这个插件"))?;
                let mut params = json!({ "pluginName": plugin["name"] });
                match word(&market["path"]) {
                    Some(path) => params["marketplacePath"] = json!(path),
                    None => params["remoteMarketplaceName"] = market["name"].clone(),
                }
                let done = request(conn, "plugin/install", params).await?;
                let pending = items(&done["appsNeedingAuth"]).filter_map(|app| word(&app["name"])).collect::<Vec<_>>();
                return Ok(if pending.is_empty() {
                    KernelActionResult::note("已安装，新对话里生效")
                } else {
                    KernelActionResult::note(format!("已安装，还要在 Codex 里登录：{}", pending.join("、")))
                });
            }
            A::RemovePlugin { id } => {
                request(conn, "plugin/uninstall", json!({ "pluginId": text(&id, nameLimit)? })).await?;
                return Ok(KernelActionResult::default());
            }
            A::AddMarketplace { source } => {
                let added = request(conn, "marketplace/add", json!({ "source": text(&source, 2048)? })).await?;
                let name = added["marketplaceName"].as_str().unwrap_or_default();
                let note = if added["alreadyAdded"] == true { "已经添加过" } else { "已添加" };
                return Ok(KernelActionResult::note(format!("{note}插件市场「{name}」")));
            }
            A::RemoveMarketplace { name } => {
                request(conn, "marketplace/remove", json!({ "marketplaceName": text(&name, nameLimit)? })).await?;
                return Ok(KernelActionResult::default());
            }
            A::UpdateMarketplace { name } => {
                let done = request(conn, "marketplace/upgrade", json!({ "marketplaceName": text(&name, nameLimit)? })).await?;
                let failed = items(&done["errors"]).find_map(|error| word(&error["message"]).or_else(|| word(error)));
                return match failed {
                    Some(reason) => Err(AcpError::badGateway("CODEX_ACTION_FAILED", readableError(reason))),
                    None => Ok(KernelActionResult::note("已更新")),
                };
            }
            A::Hooks => {
                let result = request(conn, "hooks/list", json!({ "cwds": [dir] })).await?;
                items(&result["data"])
                    .filter(|entry| matchesDir(entry, dir))
                    .flat_map(|entry| {
                        items(&entry["hooks"]).filter_map(|hook| hookRow(hook, dir)).chain(items(&entry["errors"]).map(brokenRow))
                    })
                    .collect()
            }
            A::SetHook { id, trusted, enabled } => {
                let (hash, key) = id.split_once('|').ok_or_else(|| invalid("没有找到这个钩子"))?;
                let result = request(conn, "hooks/list", json!({ "cwds": [dir] })).await?;
                let known = items(&result["data"])
                    .filter(|entry| matchesDir(entry, dir))
                    .flat_map(|entry| items(&entry["hooks"]))
                    .any(|hook| hook["key"] == key && hook["currentHash"] == hash && hook["isManaged"] != true);
                if !known {
                    return Err(invalid("钩子内容已经变了，请刷新后再确认"));
                }
                let mut state = serde_json::Map::new();
                if trusted == Some(true) {
                    state.insert("trusted_hash".to_owned(), json!(hash));
                }
                if let Some(enabled) = enabled {
                    state.insert("enabled".to_owned(), json!(enabled));
                }
                let edit = json!({ "keyPath": "hooks.state", "value": { key: state }, "mergeStrategy": "upsert" });
                request(conn, "config/batchWrite", json!({ "edits": [edit], "reloadUserConfig": true })).await?;
                return Ok(KernelActionResult::note("新对话里生效"));
            }
            A::Mcp { cursor } => {
                // 会话里注入的工具包只有它自己的线程能看到。
                let bound = thread.and_then(|id| Some((self.boundConnection(id)?, id)));
                let mut params = json!({ "cursor": cursorOf(cursor.as_ref())? });
                let result = match bound {
                    Some((own, id)) => {
                        params["threadId"] = json!(id);
                        request(&own, "mcpServerStatus/list", params).await?
                    }
                    None => request(conn, "mcpServerStatus/list", params).await?,
                };
                let rows = items(&result["data"]).filter_map(mcpRow).collect();
                return Ok(KernelActionResult { items: Some(rows), nextCursor: cursorFrom(&result), ..Default::default() });
            }
            A::ReloadMcp => {
                request(conn, "config/mcpServer/reload", json!({})).await?;
                return Ok(KernelActionResult::note("已重新读取 MCP 配置"));
            }
            A::McpLogin { name } => {
                let result = request(conn, "mcpServer/oauth/login", json!({ "name": text(&name, nameLimit)? })).await?;
                let url = word(&result["authorizationUrl"]).filter(|url| url.starts_with("https://") || url.starts_with("http://"));
                let url = url.ok_or_else(|| AcpError::badGateway("ACP_BAD_RESPONSE", "Codex 没有给出登录地址"))?;
                return Ok(KernelActionResult { authUrl: Some(url.to_owned()), ..Default::default() });
            }
            _ => return Err(AcpError::unsupported("Codex 没有这个操作")),
        };
        Ok(KernelActionResult::items(rows))
    }

    fn boundConnection(&self, threadId: &str) -> Option<Arc<AcpConnection>> {
        let sessions = self.sessions.lock();
        let sess = sessions.values().find(|sess| sess.threadId.as_deref() == Some(threadId))?;
        sess.conn.clone().filter(|conn| !conn.isClosed())
    }

    /// 归这个工程的线程和下一页。工程换过文件夹的，线程仍登记在原目录，第一页一并补上。
    async fn projectThreads(&self, conn: &AcpConnection, dir: &str, mut filter: Value) -> Result<(Vec<KernelItem>, Option<String>), AcpError> {
        let owned = |page: &Value, from: &str| {
            let mine = |row: &&Value| word(&row["id"]).is_some_and(|id| self.nativeOwner(row, id, from) == dir);
            workspaceThreads(&json!({ "data": items(&page["data"]).filter(mine).collect::<Vec<_>>() }), from)
        };
        filter["cwd"] = json!(dir);
        let page = request(conn, "thread/list", filter.clone()).await?;
        let mut rows = owned(&page, dir);
        let earlier = self.projectHistory.get().filter(|_| filter["cursor"].is_null()).map(|history| history.previous(dir));
        for from in earlier.into_iter().flatten().skip(1) {
            filter["cwd"] = json!(from);
            // 原目录一时列不出，不影响现在这个目录的。
            if let Ok(page) = request(conn, "thread/list", filter.clone()).await {
                rows.extend(owned(&page, &from));
                rows.sort_by_key(|row| std::cmp::Reverse(row.at));
            }
        }
        Ok((rows, cursorFrom(&page)))
    }

    async fn requireArchived(&self, conn: &AcpConnection, dir: &str, threadId: &str) -> Result<(), AcpError> {
        let filter = json!({ "archived": true, "modelProviders": [], "includedThreadIds": [threadId], "limit": 100 });
        if self.projectThreads(conn, dir, filter).await?.0.iter().any(|row| row.id.as_deref() == Some(threadId)) {
            return Ok(());
        }
        Err(invalid("未找到当前工程内的已归档对话"))
    }
}

/// 读不出来的技能、钩子或插件市场，把原因列出来。
fn brokenRow(error: &Value) -> KernelItem {
    let path = word(&error["path"]).or_else(|| word(&error["marketplacePath"])).unwrap_or("配置");
    let name = Path::new(path).file_name().map_or_else(|| path.to_owned(), |name| name.to_string_lossy().into_owned());
    let mut row = KernelItem::new(name);
    row.detail = word(&error["message"]).map(readableError);
    badge(&mut row, "无法读取", Some(KernelTone::Danger));
    row
}
