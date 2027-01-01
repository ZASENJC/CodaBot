//! 本地项目更换目录时，历史归属、归档表和工程列表共用设置文件的一次原子提交。
use super::{Caller, Control, Fail, Out, TurnError};
use crate::routes::{harnessRemote::remoteFail, settings::storeFail, unavailable, workspace};
use crate::settings::{SettingsStore, StoreError, harnessArchivedKey, harnessProjectKey, readOptionalJson};
use coda_contracts::HarnessProjectEdit;
use coda_core::storage::ScopedFiles;
use crate::history::HistoryDirectory;
use coda_local_kernel::{acp::AcpVendorId, history::{Assignments, ProjectHistory}};
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet}, path::Path, sync::Arc};

const historyKey: &str = "harnessSessionOrigins";
const copiesKey: &str = "harnessHistoryCopies";

/// 工程自带的旧 Coda 转录有独立的工作区头。迁移副本留在应用私有目录，原文件不动。
struct Copies {
    files: ScopedFiles,
    pending: Vec<String>,
}

impl Drop for Copies {
    fn drop(&mut self) {
        for path in &self.pending { let _ = self.files.remove(path, true); }
    }
}

impl Copies {
    fn collect(&mut self, control: &Control, from: &str, to: &str, previous: &Value) -> Result<Option<Value>, StoreError> {
        let id = uuid::Uuid::new_v4().to_string();
        let relative = format!("harness/history/{id}");
        let home = control.data.join("harness").join("history").join(&id);
        let mut output = None;
        let mut copied = Map::new();
        let existing = previous.as_object().into_iter().flat_map(|all| all.values())
            .filter_map(Value::as_array).flatten().filter(|batch| batch["origin"] == from)
            .filter_map(|batch| batch["files"].as_object()).flatten()
            .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned()))).collect();
        for directory in [from, to] {
            let path = Path::new(directory);
            if !path.is_absolute() || coda_core::path::isSameOrWithinPath(&control.data, path)
                || coda_core::path::isSameOrWithinPath(&control.bots, path)
            {
                return Err(conflict());
            }
            if !path.join(".agent/sessions").try_exists().map_err(|_| conflict())? { continue; }
            if coda_core::path::canonicalizePath(path).ok().as_deref() != Some(path) { return Err(conflict()); }
            if output.is_none() {
                self.files.mkdir(&format!("{relative}/.agent/sessions"), true)?;
                self.pending.push(relative.clone());
                output = Some(ScopedFiles::openUnleased(&home.join(".agent/sessions"))?);
            }
            let source = HistoryDirectory::open(directory, ".agent/sessions", "harnessHistory").map_err(|_| conflict())?;
            source.projectCopies(from, &home.to_string_lossy(), output.as_ref().ok_or_else(conflict)?, &existing, &mut copied)
                .map_err(|_| StoreError::bad("旧 Coda 会话读取失败，已保留原项目位置"))?;
        }
        if !copied.is_empty() {
            return Ok(Some(json!({"id":id, "origin":from, "files":copied})));
        }
        if output.is_some() {
            self.files.remove(&relative, true)?;
            self.pending.pop();
        }
        Ok(None)
    }
}

fn assignments(map: &Map<String, Value>) -> Result<Assignments, StoreError> {
    map.get(historyKey).cloned().map(serde_json::from_value).transpose()
        .map(Option::unwrap_or_default).map_err(|_| StoreError::bad("项目历史索引损坏，未更改项目"))
}

pub(in crate::routes) fn restore(store: &Arc<SettingsStore>, history: &ProjectHistory) {
    match store.read().and_then(|map| assignments(&map)) {
        Ok(rows) => history.install(rows),
        Err(_) => tracing::warn!("未能读取 Harness 项目历史归属"),
    }
    let store = store.clone();
    history.onCarry(move |changed| {
        let saved = store.update(|map| {
            let mut rows = assignments(map)?;
            rows.amend(changed);
            map.insert(historyKey.into(), json!(rows));
            Ok(())
        });
        if saved.is_err() { tracing::warn!("未能记下 Harness 会话的新编号"); }
    });
}

/// 收回原文件夹之后的归属，以及会话离开的目录。
pub(in crate::routes) struct Reclaim {
    rows: Assignments,
    left: HashSet<String>,
}

impl Reclaim {
    pub(in crate::routes) async fn finish(self, control: &Control) {
        control.kernels.history.install(self.rows);
        release(control, self.left).await;
    }
}

/// 让离开的目录里闲着的内核进程放开会话，新位置才能接着写。
async fn release(control: &Control, directories: impl IntoIterator<Item = String>) {
    for directory in directories {
        for hub in control.kernels.started() { hub.releaseProject(&directory).await; }
    }
}

/// 项目列表变了以后调用：原文件夹重新成为项目，而会话搬去的位置已经不是项目时，会话、归档和旧 Coda 转录都收回来。没有变化时为空。
pub(in crate::routes) fn reclaim(map: &mut Map<String, Value>, history: &ProjectHistory) -> Result<Option<Reclaim>, StoreError> {
    let listed = map.get("settings").map(|all| &all["stores"][harnessProjectKey]["projectList"]);
    let projects: HashSet<String> = listed.and_then(Value::as_array).into_iter().flatten()
        .filter_map(|row| row["directory"].as_str().map(str::to_owned)).collect();
    let mut rows = assignments(map)?;
    let back = history.reclaim(&mut rows, &projects);
    let mut returned = Vec::new();
    if let Some(copies) = map.get_mut(copiesKey).and_then(Value::as_object_mut) {
        copies.retain(|owner, batches| {
            let Some(list) = batches.as_array_mut().filter(|_| !projects.contains(owner)) else { return true };
            list.retain(|batch| {
                let home = batch["origin"].as_str().filter(|dir| projects.contains(*dir));
                if let Some(home) = home { returned.push((home.to_owned(), batch.clone())); }
                home.is_none()
            });
            !list.is_empty()
        });
        for (home, batch) in &returned {
            copies.entry(home.clone()).or_insert_with(|| json!([])).as_array_mut().ok_or_else(conflict)?.push(batch.clone());
        }
    }
    if back.is_none() && returned.is_empty() { return Ok(None); }
    let back = back.unwrap_or_default();
    if let Some(table) = map.get_mut("settings").and_then(|all| all.get_mut(harnessArchivedKey)).and_then(Value::as_object_mut) {
        for item in &back {
            // 归档表里本机内核的键是 `acp:<内核>:<编号>`，远程终端的是 `tui:<适配器>:<编号>`，归属记录里后者带的是主机。
            let remote = item.key.strip_prefix("tui:").and_then(|rest| rest.rsplit_once(':')).map(|(_, id)| format!(":{id}"));
            let matches = |file: &Value| file.as_str().is_some_and(|file| match &remote {
                Some(id) => file.starts_with("tui:") && file.ends_with(id.as_str()),
                None => file.strip_prefix("acp:") == Some(item.key.as_str()),
            });
            let Some(list) = table.get_mut(&item.from).and_then(Value::as_array_mut) else { continue };
            let Some(index) = list.iter().position(matches) else { continue };
            let file = list.remove(index);
            table.entry(item.to.clone()).or_insert_with(|| json!([])).as_array_mut().ok_or_else(conflict)?.push(file);
        }
    }
    map.insert(historyKey.into(), json!(rows));
    Ok(Some(Reclaim { rows, left: back.into_iter().map(|item| item.from).collect() }))
}

fn conflict() -> StoreError {
    StoreError { status: 409, code: None, message: "项目位置已变化或被占用，请重新打开本地项目设置".into() }
}

fn owner(row: &Value) -> Option<&str> {
    row["primaryDirectory"].as_str().or_else(|| row["directory"].as_str())
}

fn replace(state: &mut Value, edit: &HarnessProjectEdit) -> Result<(), StoreError> {
    let primary = edit.original.first().ok_or_else(conflict)?;
    let target = &edit.folders.first().ok_or_else(conflict)?.directory;
    let current = state["project"]["directory"].as_str().map(str::to_owned);
    let list = state["projectList"].as_array_mut().ok_or_else(conflict)?;
    let previous: Vec<_> = list.iter().filter(|row| owner(row) == Some(primary)).collect();
    if previous.first().is_none_or(|row| row["name"] != edit.old_name)
        || previous.len() != edit.original.len()
        || previous.iter().zip(&edit.original).any(|(row, dir)| row["directory"] != *dir)
    {
        return Err(conflict());
    }
    let index = list.iter().position(|row| row["directory"] == *primary).ok_or_else(conflict)?;
    let mut active = target.clone();
    let mut folders = Vec::new();
    for folder in &edit.folders {
        let dir = &folder.directory;
        if list.iter().any(|row| row["directory"] == *dir && owner(row) != Some(primary)) {
            return Err(conflict());
        }
        let origin = folder.origin.as_ref().unwrap_or(dir);
        let old = previous.iter().find(|row| row["directory"] == *origin);
        if current.as_ref() == Some(origin) {
            active.clone_from(dir);
        }
        let mut row = json!({"directory":dir, "name":edit.name,
            "lastOpenedAt":old.and_then(|item| item["lastOpenedAt"].as_u64()).unwrap_or_default()});
        if dir != target {
            let label = Path::new(dir).file_name().and_then(|s| s.to_str()).unwrap_or(dir);
            row["primaryDirectory"] = json!(target);
            row["name"] = json!(format!("{} · {label}", edit.name));
        }
        folders.push(row);
    }
    list.retain(|row| owner(row) != Some(primary));
    list.splice(index..index, folders);
    if current.as_ref().is_some_and(|dir| edit.original.contains(dir)) {
        let next = list.iter().find(|item| item["directory"] == active).cloned().ok_or_else(conflict)?;
        state["project"] = next;
    }
    state["revision"] = json!(uuid::Uuid::new_v4());
    Ok(())
}

fn moveArchived(control: &Control, settings: &mut Value, moves: &HashMap<String, String>) -> Result<(), StoreError> {
    let Some(table) = settings.get_mut(harnessArchivedKey) else { return Ok(()) };
    let table = table.as_object_mut().ok_or_else(conflict)?;
    for (from, to) in moves {
        let Some(old) = table.remove(from) else { continue };
        let target = table.entry(to.clone()).or_insert_with(|| json!([])).as_array_mut().ok_or_else(conflict)?;
        for file in old.as_array().ok_or_else(conflict)? {
            if !target.contains(file) { target.push(file.clone()); }
            if let Some(id) = file.as_str().and_then(|key| key.strip_prefix("acp:codex:"))
                && let Some(real) = control.kernels.known(AcpVendorId::Codex).and_then(|hub| hub.lastingId(id))
            {
                let key = json!(format!("acp:codex:{real}"));
                if !target.contains(&key) { target.push(key); }
            }
        }
    }
    Ok(())
}

fn indexed(control: &Control, moves: &HashMap<String, String>) -> Result<HashMap<String, String>, Fail> {
    let mut rows = HashMap::new();
    for session in control.harnessHub().ccSessions().map_err(remoteFail)?.sessions {
        if let Some(directory) = session.project {
            rows.insert(format!("tui:{}:{}", session.hostId, session.sessionId), directory);
        }
    }
    let files = ScopedFiles::openUnleased(&control.data).map_err(|_| unavailable())?;
    for (vendor, path) in [("grok", "harness/grokCodaSessions.json"), ("claude", "harness/claude/grokCodaSessions.json")] {
        let Some(data) = readOptionalJson(&files, path).map_err(|_| unavailable())? else { continue };
        for (id, summary) in data.as_object().ok_or_else(unavailable)? {
            let dir = summary["cwd"].as_str().ok_or_else(unavailable)?;
            rows.insert(format!("{vendor}:{id}"), dir.to_owned());
        }
    }
    let mut indexes = AcpVendorId::BUILTINS.into_iter().filter(|vendor| *vendor != AcpVendorId::Codex)
        .map(|vendor| (vendor.asStr().to_owned(), format!("harness/{}Sessions.json", vendor.filePrefix())))
        .collect::<HashMap<_, _>>();
    for from in moves.keys() {
        for key in control.kernels.registry.projectKernels(control, from).map_err(crate::routes::harnessAcp::acpFail)? {
            indexes.insert(key.clone(), format!("harness/kernels/sessions/{key}/genericSessions.json"));
        }
    }
    for (key, file) in indexes {
        let Some(data) = readOptionalJson(&files, &file).map_err(|_| unavailable())? else { continue };
        for (id, dir) in data.as_object().ok_or_else(unavailable)? {
            let dir = dir.as_str().ok_or_else(unavailable)?;
            rows.insert(format!("{key}:{id}"), dir.to_owned());
        }
    }
    Ok(rows)
}

pub(super) async fn edit(control: &Arc<Control>, caller: &Caller, edit: HarnessProjectEdit) -> Result<Out, Fail> {
    let (out, left) = commit(control.clone(), caller.clone(), edit).await?;
    release(control, left).await;
    Ok(out)
}

/// 返回回执和会话离开的目录。
async fn commit(control: Arc<Control>, caller: Caller, edit: HarnessProjectEdit) -> Result<(Out, HashSet<String>), Fail> {
    tokio::task::spawn_blocking(move || {
        let _lock = control.kernels.editingProject.lock();
        let mut moves = HashMap::new();
        let mut destinations = HashSet::new();
        let mut origins = HashSet::new();
        if edit.name.trim().is_empty() || edit.name != edit.name.trim() || edit.folders.is_empty() {
            return Err(TurnError::bad("请填写项目名称并保留至少一个文件夹").into());
        }
        for folder in &edit.folders {
            let dir = &folder.directory;
            let root = workspace::resolveWorkspace(&control.data, &control.bots, &caller, dir)?;
            if root.to_str() != Some(dir.as_str()) || !destinations.insert(root) {
                return Err(TurnError::bad("项目位置已变化或重复，请重新选择").into());
            }
            if let Some(origin) = &folder.origin {
                if !edit.original.contains(origin) || !origins.insert(origin) {
                    return Err(TurnError::bad("原文件夹不属于此项目或重复").into());
                }
                if origin != dir {
                    moves.insert(origin.clone(), dir.clone());
                }
            }
        }
        if moves.keys().any(|source| edit.folders.iter().any(|folder| folder.directory == *source)) {
            return Err(TurnError::bad("请先保存更换结果，再添加原位置").into());
        }
        let mut guards = Vec::new();
        let mut stalled = Vec::new();
        for directory in moves.keys() {
            guards.push(control.kernels.history.gate(directory).try_write_owned()
                .map_err(|_| TurnError::busy("会话正在启动，请稍后再更换项目位置"))?);
            if control.kernels.started().any(|hub| match hub {
                coda_local_kernel::acp::KernelHub::Acp(h) => h.projectBusy(directory),
                coda_local_kernel::acp::KernelHub::Codex(h) => h.projectBusy(directory),
            }) {
                return Err(TurnError::busy("原文件夹有正在运行的会话，请先等待它结束").into());
            }
            // 原文件夹已经不在磁盘上的，工作流不可能再做下去，主会话也打不开、没处点停止：换好以后替主人停掉。
            let open = control.sessions().flows.openIn(directory);
            if !open.is_empty() && Path::new(directory).is_dir() {
                return Err(TurnError::busy("这个项目还有没结束的工作流，请先完成或停止它再更换位置").into());
            }
            stalled.extend(open);
        }
        let indexed = if moves.is_empty() { HashMap::new() } else { indexed(&control, &moves)? };
        let history = &control.kernels.history;
        let mut copies = Copies {
            files: ScopedFiles::openUnleased(&control.data).map_err(|_| unavailable())?,
            pending: Vec::new(),
        };
        let saved = Value::Object(control.settings.read().map_err(storeFail)?);
        let mut expected = saved["settings"]["stores"][harnessProjectKey].clone();
        replace(&mut expected, &edit).map_err(storeFail)?;
        let mut additions = HashMap::new();
        for (from, to) in &moves {
            if let Some(key) = copies.collect(&control, from, to, &saved[copiesKey]).map_err(storeFail)? {
                additions.insert(to.clone(), key);
            }
        }
        let (rows, left, result) = control.settings.update(|map| {
            let mut rows = assignments(map)?;
            let settings = map.get_mut("settings").ok_or_else(conflict)?;
            let state = settings.get_mut("stores").and_then(|v| v.get_mut(harnessProjectKey)).ok_or_else(conflict)?;
            replace(state, &edit)?;
            let workspace = state.clone();
            moveArchived(&control, settings, &moves)?;
            if !moves.is_empty() {
                let previous = map.entry(copiesKey).or_insert_with(|| json!({})).as_object_mut().ok_or_else(conflict)?;
                for (from, to) in &moves {
                    let mut ids = previous.remove(from).unwrap_or_else(|| json!([]));
                    let ids = ids.as_array_mut().ok_or_else(conflict)?;
                    if let Some(key) = additions.remove(to) { ids.push(key); }
                    if !ids.is_empty() {
                        previous.entry(to.clone()).or_insert_with(|| json!([])).as_array_mut().ok_or_else(conflict)?.append(ids);
                    }
                }
                history.relocate(&mut rows, &moves, indexed);
                map.insert(historyKey.into(), json!(rows));
            }
            let mut left: HashSet<String> = moves.keys().cloned().collect();
            let back = reclaim(map, history)?;
            let rows = match back {
                Some(back) => { left.extend(back.left); Some(back.rows) }
                None => (!moves.is_empty()).then_some(rows),
            };
            Ok((rows, left, json!({"workspace":workspace, "archived":map["settings"][harnessArchivedKey]})))
        }).map_err(storeFail)?;
        copies.pending.clear();
        if let Some(rows) = rows { history.install(rows); }
        for id in stalled { super::drive::stop(&control, &id, Some("原文件夹已不存在")); }
        Ok((Out::Data(result), left))
    }).await.map_err(|_| unavailable())?
}
