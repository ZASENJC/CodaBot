use super::*;
use crate::interactions::{PageChannel, PageKind};

#[async_trait]
impl ManagementHost for DesktopHost {
    fn interactions(&self) -> &Arc<Interactions> {
        &self.interactions
    }
    fn pageChannels(
        &self,
        context: &RequestContext,
        kind: PageKind,
    ) -> Vec<(PathBuf, Arc<PageChannel>)> {
        self.runs
            .executions()
            .into_iter()
            .filter_map(|e| e.page(context, kind))
            .collect()
    }
    async fn resolveHistory(
        &self,
        context: &RequestContext,
        directory: &str,
        action: WorkAction,
        file: Option<&str>,
    ) -> Result<HistoryTarget, TurnError> {
        let workspace = self.resolveWorkspace(context, directory)?;
        let homeCanon = coda_core::path::canonicalizePath(&self.bots).ok();
        let isHome = homeCanon.as_ref().is_some_and(|h| {
            coda_core::path::isSameOrWithinPath(h, &workspace)
                && coda_core::path::isSameOrWithinPath(&workspace, h)
        });
        let paired = matches!(context.source, RequestSource::Paired(_));
        let mut subdir = ".agent/sessions";
        if paired
            && !isHome
            && homeCanon
                .as_ref()
                .is_some_and(|h| coda_core::path::isSameOrWithinPath(h, &workspace))
        {
            return Err(TurnError::forbidden("共享连接不能访问 Coda 内部目录"));
        }
        if matches!(action, WorkAction::GoalGet | WorkAction::GoalWrite) {
            let sessionFile = file.ok_or_else(|| TurnError::bad("缺少会话文件"))?;
            self.ensureGoalEligible(context, &workspace, sessionFile, false, true)?;
        }
        if isHome && !matches!(context.source, RequestSource::Local) {
            if matches!(action, WorkAction::Get) {
                let file = file.ok_or_else(|| TurnError::bad("缺少会话文件"))?;
                self.botName(file, context).map_err(turnError)?;
                if paired {
                    // 对齐旧 routes/agent/get.ts：配对设备首次查看未开聊 Bot 时先建立受限线程再读取。
                    let host = self.clone();
                    let home = workspace.clone();
                    let sessionFile = file.to_owned();
                    tokio::task::spawn_blocking(move || {
                        host.ensureRestrictedThreadSync(&home, &sessionFile)
                    })
                    .await
                    .map_err(turnError)??;
                    subdir = ".agent/sessions/devices";
                }
            } else if paired {
                return Err(TurnError::forbidden("共享连接不能修改 Coda 内部会话"));
            }
        }
        let dir = if matches!(
            action,
            WorkAction::Get
                | WorkAction::GoalGet
                | WorkAction::List
                | WorkAction::Answer
                | WorkAction::CanvasResult
        ) {
            HistoryDirectory::open(
                workspace
                    .to_str()
                    .ok_or_else(|| TurnError::bad("无效工作区"))?,
                subdir,
                self.workspaceClient(&workspace, context),
            )
            .map_err(turnError)?
        } else {
            self.history(&workspace, subdir, context)?
        };
        #[cfg(feature = "harness")]
        let mut copies = Vec::new();
        #[cfg(feature = "harness")]
        let mut originals = HashSet::new();
        // 同一个文件夹也是 Work 工程时，它的对话还在原处接着用：Harness 换了文件夹不能把它们藏起来，也不能用搬走那刻的副本顶替。
        #[cfg(feature = "harness")]
        let inUse = workspace.join(".coda.json").is_file();
        #[cfg(feature = "harness")]
        if context.localOwner && !isHome && !paired && matches!(action, WorkAction::List | WorkAction::Get | WorkAction::Rename | WorkAction::Archive) {
            let settings = self.settings().map_err(turnError)?;
            let path = workspace.to_string_lossy();
            let batches = &settings["harnessHistoryCopies"];
            // 只遮蔽已迁走的同一实例。原位置复用时同名的新会话仍属于新项目。
            for (owner, group) in batches.as_object().into_iter().flatten().filter(|_| !inUse) {
                if owner == path.as_ref() { continue; }
                for batch in group.as_array().into_iter().flatten().filter(|b| b["origin"] == path.as_ref()) {
                    for (name, id) in batch["files"].as_object().into_iter().flatten() {
                        if file.is_some_and(|f| f != name) { continue; }
                        if dir.syncIdentity(name).is_ok_and(|actual| *id == actual) {
                            originals.insert(name.clone());
                        }
                    }
                }
            }
            if let Some(keys) = batches[path.as_ref()].as_array() {
                for batch in keys {
                    let Some(id) = batch["id"].as_str().and_then(|s| uuid::Uuid::parse_str(s).ok()) else { continue };
                    let relative = Path::new("harness").join("history").join(id.to_string());
                    let home = self.data.join(&relative);
                    // 数据目录本身可以经过符号链接，它里面的这一段不行。
                    let real = |path: &Path| coda_core::path::canonicalizePath(path).ok();
                    if real(&home).is_none_or(|home| real(&self.data).map(|data| data.join(&relative)) != Some(home)) { continue; }
                    let copy = HistoryDirectory::open(&home.to_string_lossy(), subdir, &self.sessionClient).map_err(turnError)?;
                    if let Some(name) = file {
                        let kept = inUse && dir.syncIdentity(name).is_ok_and(|actual| batch["files"][name] == actual);
                        if !kept && batch["files"].get(name).is_some() && copy.read(name).is_ok() {
                            let directory = if matches!(action, WorkAction::Get) { copy } else { self.history(&home, subdir, context)? };
                            return Ok(HistoryTarget {
                                workspace: home, directory, file: Some(name.to_owned()), botHome: false,
                                projectCopies: vec![], originals: HashSet::new(), inUse: false,
                            });
                        }
                    } else {
                        copies.push(copy);
                    }
                }
            }
            if file.is_some_and(|name| originals.contains(name)) {
                return Err(TurnError::bad("项目位置已更换，请从新位置打开会话"));
            }
        }
        Ok(HistoryTarget {
            #[cfg(feature = "harness")]
            originals,
            #[cfg(feature = "harness")]
            projectCopies: copies,
            #[cfg(feature = "harness")]
            inUse,
            botHome:isHome,
            workspace,
            directory: dir,
            file: file.map(str::to_owned),
        })
    }
    fn activeHistory(
        &self,
        target: &HistoryTarget,
        file: &str,
    ) -> Result<Option<ActiveHistory>, TurnError> {
        let rel = target.directory.threadName(file);
        let Some(exec) = self.runs.get(&target.workspace, &rel) else {
            return Ok(None);
        };
        Ok(exec
            .activeSnapshot()
            .map_err(turnError)?
            .map(|(work, leaf, messages)| ActiveHistory {
                work,
                leaf,
                messages,
                goalRunning: exec.goalRunning(),
            }))
    }
    fn renameActive(
        &self,
        target: &HistoryTarget,
        file: &str,
        name: &str,
    ) -> Result<Option<String>, TurnError> {
        let rel = target.directory.threadName(file);
        let Some(writer) = self
            .runs
            .get(&target.workspace, &rel)
            .and_then(|e| e.writer())
        else {
            return Ok(None);
        };
        writer
            .append(json!({"type":"session_info","name":name}))
            .map_err(turnError)?;
        Ok(Some(name.into()))
    }
    fn activeChildren(&self, target: &HistoryTarget) -> HashSet<String> {
        self.runs.files(&target.workspace)
    }
    fn beforeMutateGroupFile(&self, _target: &HistoryTarget, file: &str) -> Result<(), TurnError> {
        match self.existingGroupRooms() {
            Some(hub) => hub.releaseWriterForMutation(file),
            None => Ok(()),
        }
    }
    fn onSessionRenamed(&self, _target: &HistoryTarget, file: &str) {
        if let Some(hub) = self.existingGroupRooms() {
            hub.notifyRosterOrConfigChanged(file);
        }
    }
    fn onMessagesDeleted(&self, _target: &HistoryTarget, file: &str, deletedIds: &[String]) {
        if let Some(hub) = self.existingGroupRooms() {
            hub.onMessagesDeleted(file, deletedIds);
        }
    }
}
