//! 工作流代开的子会话名单。会话归属只在内存里，应用重启后，或页面、手机、来信按默认归属打开时，靠它认回来。

use crate::{acp::AcpError, codex::hub::writeJsonAtomic, scope::StepAccess};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 最多记住多少个，超出丢最早的。
const maxSteps: usize = 512;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StepSession {
    id: String,
    access: StepAccess,
}

/// 按加入先后排列，每次变动都写回 `<前缀>StepSessions.json`。
pub(crate) struct StepSessions {
    dir: PathBuf,
    fileName: String,
    list: Mutex<Vec<StepSession>>,
}

impl StepSessions {
    pub fn load(dir: &Path, prefix: &str) -> Self {
        let fileName = format!("{prefix}StepSessions.json");
        let saved = std::fs::read(dir.join(&fileName)).ok();
        let mut list: Vec<StepSession> = saved.and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        // 没开始的 Codex 草稿只在内存里，重启后就没了。
        list.retain(|step| !step.id.starts_with("draft-"));
        Self { dir: dir.to_owned(), fileName, list: Mutex::new(list) }
    }

    pub fn get(&self, id: &str) -> Option<StepAccess> {
        self.list.lock().iter().find(|step| step.id == id).map(|step| step.access)
    }

    pub fn ids(&self) -> Vec<String> {
        self.list.lock().iter().map(|step| step.id.clone()).collect()
    }

    /// 写不进磁盘就不登记：重启后认不出来，只读的会变成普通会话。
    pub fn add(&self, id: &str, access: StepAccess) -> Result<(), AcpError> {
        self.change(|list| list.push(StepSession { id: id.to_owned(), access }))
    }

    /// Codex 草稿开始后换成长期编号。
    pub fn rename(&self, from: &str, to: &str) -> Result<(), AcpError> {
        self.change(|list| {
            if let Some(step) = list.iter_mut().find(|step| step.id == from) {
                to.clone_into(&mut step.id);
            }
        })
    }

    pub fn remove(&self, id: &str) {
        if self.get(id).is_some() {
            let _ = self.change(|list| list.retain(|step| step.id != id));
        }
    }

    fn change(&self, edit: impl FnOnce(&mut Vec<StepSession>)) -> Result<(), AcpError> {
        let mut list = self.list.lock();
        let mut next = list.clone();
        edit(&mut next);
        next.drain(..next.len().saturating_sub(maxSteps));
        let bytes = serde_json::to_vec(&next).map_err(|error| unsaved(&error.to_string()))?;
        writeJsonAtomic(&self.dir, &self.fileName, &bytes).map_err(|error| unsaved(&error.message))?;
        *list = next;
        Ok(())
    }
}

fn unsaved(reason: &str) -> AcpError {
    AcpError::unavailable("INDEX_WRITE_FAILED", format!("没能记下工作流的子会话：{reason}"))
}
