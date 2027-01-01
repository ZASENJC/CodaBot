//! Harness 按会话 ID 迁移，未登记的原生历史按来源及迁移时点确认归属。
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::{collections::{BTreeMap, HashMap, HashSet}, sync::{Arc, OnceLock, Weak}};
use tokio::sync::RwLock as Gate;

#[derive(Clone, Serialize, Deserialize)]
pub struct Assignment {
    pub directory: String,
    /// 会话待过的目录，第一个是内核里登记的。
    pub origins: Vec<String>,
    /// 内核只肯在原目录续接时，在新目录派生出的编号。之后以它为准，原会话不再列出。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carried: Option<String>,
    /// 派生之前待过的目录，收回原文件夹时要认。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub past: Vec<String>,
}

impl Assignment {
    fn at(directory: &str) -> Self {
        Self { directory: directory.to_owned(), origins: Vec::new(), carried: None, past: Vec::new() }
    }

    fn shift(&mut self, directory: &str) {
        let left = std::mem::replace(&mut self.directory, directory.to_owned());
        if !self.origins.contains(&left) { self.origins.push(left); }
    }
}

/// Windows 不分大小写：终端里开的会话可能记成 `c:\…`。
fn same(a: &str, b: &str) -> bool {
    a == b || cfg!(windows) && a.eq_ignore_ascii_case(b)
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

/// 收回原文件夹的会话：键、原来所在的位置、现在的位置。
pub struct Reclaimed {
    pub key: String,
    pub from: String,
    pub to: String,
}

impl Assignments {
    /// 原文件夹重新成为项目，而会话搬去的位置已经不是项目时，会话回到原文件夹。位置还在列表里的不动；没有变化时为空。
    fn reclaim(&mut self, projects: &HashSet<String>) -> Option<Vec<Reclaimed>> {
        let mut back = Vec::new();
        for (key, row) in &mut self.sessions {
            if row.carried.is_some() || projects.contains(&row.directory) { continue; }
            let home = row.origins.iter().rev().chain(row.past.iter().rev()).find(|dir| projects.contains(*dir)).cloned();
            let Some(home) = home else { continue };
            let from = row.directory.clone();
            row.shift(&home);
            back.push(Reclaimed { key: key.clone(), from, to: home });
        }
        // 没登记过的原生会话按搬家时点认归属，同样不再跟去已经移除的位置。
        let changes = std::mem::take(&mut self.locations);
        for (index, change) in changes.iter().enumerate() {
            let end = changes[index + 1..].iter().fold(&change.to, |end, next| if &next.from == end { &next.to } else { end });
            if !projects.contains(&change.from) || projects.contains(end) { self.locations.push(change.clone()); }
        }
        (!back.is_empty() || self.locations.len() != changes.len()).then_some(back)
    }

    pub fn amend(&mut self, rows: Vec<(String, Assignment)>) {
        self.sessions.extend(rows);
    }
}

type Saver = Arc<dyn Fn(Vec<(String, Assignment)>) + Send + Sync>;

#[derive(Default)]
pub struct ProjectHistory {
    saver: OnceLock<Saver>,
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
        let rows = self.assigned.read();
        for change in rows.locations.iter().rev() {
            if paths.contains(&change.to) && !paths.contains(&change.from) {
                paths.push(change.from.clone());
            }
        }
        // 收回原文件夹的会话，内核可能登记在它中途待过的目录。
        for dir in rows.sessions.values().filter(|row| row.carried.is_none() && row.directory == directory).flat_map(|row| &row.origins) {
            if !paths.contains(dir) { paths.push(dir.clone()); }
        }
        paths
    }

    /// 会话现在归 `directory`，内核里却登记在别的目录时，返回内核认得的那个。
    pub fn home(&self, vendor: &str, id: &str, directory: &str) -> Option<String> {
        let rows = self.assigned.read();
        let row = rows.sessions.get(&format!("{vendor}:{id}")).filter(|row| same(&row.directory, directory))?;
        row.origins.first().filter(|home| !same(home, directory)).cloned()
    }

    /// 会话已在新目录派生出另一个编号时，返回现在用的编号。
    pub fn carried(&self, vendor: &str, id: &str) -> Option<String> {
        let rows = self.assigned.read();
        let mut next = rows.sessions.get(&format!("{vendor}:{id}"))?.carried.as_ref()?;
        // 每换一次文件夹派生一次，顺着找到最新的一个。
        for _ in 0..rows.sessions.len() {
            let Some(later) = rows.sessions.get(&format!("{vendor}:{next}")).and_then(|row| row.carried.as_ref()) else { break };
            next = later;
        }
        Some(next.clone())
    }

    /// 已被新编号代替、不该再列出的会话。
    pub fn replaced(&self, vendor: &str) -> Vec<String> {
        let prefix = format!("{vendor}:");
        self.assigned.read().sessions.iter().filter(|(_, row)| row.carried.is_some())
            .filter_map(|(key, _)| key.strip_prefix(&prefix).map(str::to_owned)).collect()
    }

    /// 派生出了新编号：原会话不再列出，新会话记着它从哪里来。返回落盘的动作，没有宿主时为空。
    pub fn carry(&self, vendor: &str, id: &str, next: &str, directory: &str) -> Option<impl FnOnce() + Send + 'static> {
        let (old, new) = (format!("{vendor}:{id}"), format!("{vendor}:{next}"));
        let rows = {
            let mut rows = self.assigned.write();
            let mut source = rows.sessions.get(&old).cloned().unwrap_or_else(|| Assignment::at(directory));
            let mut made = Assignment::at(directory);
            made.origins.push(directory.to_owned());
            made.past.extend(source.past.iter().chain(&source.origins).filter(|dir| *dir != directory).cloned());
            source.carried = Some(next.to_owned());
            let changed = vec![(old, source), (new, made)];
            rows.amend(changed.clone());
            changed
        };
        let save = self.saver.get()?.clone();
        Some(move || save(rows))
    }

    pub fn onCarry(&self, save: impl Fn(Vec<(String, Assignment)>) + Send + Sync + 'static) {
        let _ = self.saver.set(Arc::new(save));
    }

    /// 项目列表变了以后收回会话，见 [`Assignments::reclaim`]。`rows` 是磁盘上的记录，先补上还没落盘的。
    pub fn reclaim(&self, rows: &mut Assignments, projects: &HashSet<String>) -> Option<Vec<Reclaimed>> {
        for (key, row) in &self.assigned.read().sessions {
            rows.sessions.entry(key.clone()).or_insert_with(|| row.clone());
        }
        rows.reclaim(projects)
    }

    pub fn needsCreatedAt(&self, vendor: &str, id: &str, directory: &str, updated: Option<u64>) -> bool {
        let rows = self.assigned.read();
        !rows.sessions.contains_key(&format!("{vendor}:{id}"))
            && rows.locations.iter().find(|s| same(&s.from, directory))
                .is_some_and(|s| updated.is_none_or(|t| t == 0 || t > s.until))
    }

    /// 未被 Coda 登记过的原生会话只认内核给出的原目录和迁移前时间。旧位置后来新建的会话不跟随。
    pub fn native(&self, vendor: &str, id: &str, directory: &str, time: Option<u64>) -> String {
        let key = format!("{vendor}:{id}");
        let mut rows = self.assigned.write();
        if let Some(row) = rows.sessions.get(&key) {
            if same(&row.directory, directory) || row.origins.iter().any(|dir| same(dir, directory)) {
                return row.directory.clone();
            }
            return directory.to_owned();
        }
        let mut owner = directory.to_owned();
        let Some(time) = time.filter(|t| *t > 0) else { return owner };
        let mut origins = Vec::new();
        for change in &rows.locations {
            if same(&change.from, &owner) && time <= change.until {
                origins.push(owner);
                owner = change.to.clone();
            }
        }
        if !origins.is_empty() {
            rows.sessions.insert(key, Assignment { origins, ..Assignment::at(&owner) });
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
        (!same(&entry.directory, directory) && entry.origins.iter().any(|d| same(d, directory))).then(|| entry.directory.clone())
    }

    pub fn sources(&self, vendor: &str, directory: &str) -> BTreeMap<String, Vec<String>> {
        let prefix = format!("{vendor}:");
        let mut result = BTreeMap::new();
        for (key, row) in &self.assigned.read().sessions {
            if row.carried.is_none() && row.directory == directory && let Some(id) = key.strip_prefix(&prefix) {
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
                rows.sessions.entry(key).or_insert_with(|| Assignment::at(&directory));
            }
        }
        for row in rows.sessions.values_mut() {
            if let Some(target) = moves.get(&row.directory) { row.shift(target); }
        }
    }
}
