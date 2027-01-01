//! Harness 按会话 ID 迁移，未登记的原生历史按来源及迁移时点确认归属。
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::{collections::{BTreeMap, HashMap}, sync::{Arc, Weak}};
use tokio::sync::RwLock as Gate;

#[derive(Clone, Serialize, Deserialize)]
pub struct Assignment {
    pub directory: String,
    pub origins: Vec<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Location {
    from: String,
    to: String,
    until: u64,
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Assignments {
    sessions: BTreeMap<String, Assignment>,
    locations: Vec<Location>,
}

#[derive(Default)]
pub struct ProjectHistory {
    assigned: RwLock<Assignments>,
    // CLI 自己维护的历史不一定在 Coda 的索引文件里。
    observed: RwLock<HashMap<String, String>>,
    // 目录变更与开始回合互斥；不同工程互不等待。
    gates: parking_lot::Mutex<HashMap<String, Weak<Gate<()>>>>,
}

impl ProjectHistory {
    pub fn gate(&self, directory: &str) -> Arc<Gate<()>> {
        let mut gates = self.gates.lock();
        gates.retain(|_, value| value.strong_count() != 0);
        let slot = gates.entry(directory.to_owned()).or_default();
        if let Some(gate) = slot.upgrade() { return gate; }
        let gate = Arc::new(Gate::new(()));
        *slot = Arc::downgrade(&gate);
        gate
    }

    /// 只用于按原生目录补查历史，绝不在原位置执行操作。
    pub fn previous(&self, directory: &str) -> Vec<String> {
        let mut paths = vec![directory.to_owned()];
        for change in self.assigned.read().locations.iter().rev() {
            if paths.contains(&change.to) && !paths.contains(&change.from) {
                paths.push(change.from.clone());
            }
        }
        paths
    }

    pub fn needsCreatedAt(&self, vendor: &str, id: &str, directory: &str, updated: Option<u64>) -> bool {
        let rows = self.assigned.read();
        !rows.sessions.contains_key(&format!("{vendor}:{id}"))
            && rows.locations.iter().find(|s| s.from == directory)
                .is_some_and(|s| updated.is_none_or(|t| t == 0 || t > s.until))
    }

    /// 未被 Coda 登记过的原生会话只认内核给出的原目录和迁移前时间。旧位置后来新建的会话不跟随。
    pub fn native(&self, vendor: &str, id: &str, directory: &str, time: Option<u64>) -> String {
        let key = format!("{vendor}:{id}");
        let mut rows = self.assigned.write();
        if let Some(row) = rows.sessions.get(&key) {
            if row.directory == directory || row.origins.iter().any(|dir| dir == directory) {
                return row.directory.clone();
            }
            return directory.to_owned();
        }
        let mut owner = directory.to_owned();
        let Some(time) = time.filter(|t| *t > 0) else { return owner };
        let mut origins = Vec::new();
        for change in &rows.locations {
            if change.from == owner && time <= change.until {
                origins.push(owner);
                owner = change.to.clone();
            }
        }
        if !origins.is_empty() {
            rows.sessions.insert(key, Assignment { directory: owner.clone(), origins });
        }
        owner
    }

    pub fn install(&self, rows: Assignments) {
        *self.assigned.write() = rows;
    }

    pub fn observe(&self, vendor: &str, id: &str, directory: &str) {
        self.observed.write().insert(format!("{vendor}:{id}"), directory.to_owned());
    }

    pub fn moved(&self, vendor: &str, id: &str, directory: &str) -> Option<String> {
        let rows = self.assigned.read();
        let entry = rows.sessions.get(&format!("{vendor}:{id}"))?;
        (entry.directory != directory && entry.origins.iter().any(|d| d == directory)).then(|| entry.directory.clone())
    }

    pub fn sources(&self, vendor: &str, directory: &str) -> BTreeMap<String, Vec<String>> {
        let prefix = format!("{vendor}:");
        let mut result = BTreeMap::new();
        for (key, row) in &self.assigned.read().sessions {
            if row.directory == directory && let Some(id) = key.strip_prefix(&prefix) {
                result.insert(id.to_owned(), row.origins.clone());
            }
        }
        result
    }

    /// 先按每条会话保存的归属计算，所有路径只替换一次。调用方与项目设置一起原子落盘。
    pub fn relocate(&self, rows: &mut Assignments, moves: &HashMap<String, String>, mut indexed: HashMap<String, String>) {
        let until = crate::acp::timestamp::nowMs();
        for (from, to) in moves {
            rows.locations.push(Location { from: from.clone(), to: to.clone(), until });
        }
        for (key, row) in &self.assigned.read().sessions {
            rows.sessions.entry(key.clone()).or_insert_with(|| row.clone());
        }
        for (key, directory) in self.observed.read().iter() {
            indexed.entry(key.clone()).or_insert_with(|| directory.clone());
        }
        for (key, directory) in indexed {
            if moves.contains_key(&directory) {
                rows.sessions.entry(key).or_insert(Assignment { directory, origins: Vec::new() });
            }
        }
        for row in rows.sessions.values_mut() {
            if let Some(target) = moves.get(&row.directory) {
                if !row.origins.contains(&row.directory) {
                    row.origins.push(row.directory.clone());
                }
                row.directory.clone_from(target);
            }
        }
    }
}
