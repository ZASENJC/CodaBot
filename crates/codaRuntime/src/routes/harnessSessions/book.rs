//! 来往记录：消息、主人允许过的会话对与连续自动来往的轮数（harnessSessionToolkitDesign §5）。
//! 落盘只留开头一段摘要，全文在两边会话自己的记录里。没送达的消息不跨重启恢复。
use crate::privateFile::writeAtomicFile;
use coda_local_kernel::AccessLevel;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};
use tokio::sync::watch;

/// 连续这么多轮没有主人消息就暂停（§5.3）。
pub(super) const maxRounds: u32 = 10;
/// 总共留多少条记录，页面一次最多取多少条。
const maxLetters: usize = 300;
const maxListed: usize = 100;
const excerptChars: usize = 200;

/// 来往的一方，页面据此显示和跳转。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Peer {
    pub key: String,
    pub kernel: String,
    pub title: String,
    pub directory: String,
    pub project: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// 远端会话给模型看的名称：程序名加编号。它的标题多半由远端内容推出，免得夹带指令。
    #[serde(skip)]
    pub alias: Option<String>,
}

impl Peer {
    /// 给模型看的名称。
    pub fn name(&self) -> &str {
        self.alias.as_deref().unwrap_or(&self.title)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Kind {
    Message,
    Reply,
    Wake,
    /// 工作流派给一步的任务。
    Task,
    /// 工作流交给主会话的进展。
    Report,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Status {
    Waiting,
    NeedsOwner,
    Paused,
    Running,
    Done,
    Failed,
    Cancelled,
}

impl Status {
    /// 还没送到收件方。
    pub fn pending(self) -> bool {
        matches!(self, Self::Waiting | Self::NeedsOwner | Self::Paused)
    }

    pub fn ended(self) -> bool {
        !self.pending() && self != Self::Running
    }
}

/// 收件方这一轮的结论。
#[derive(Clone, Debug, Default)]
pub(super) struct Reply {
    pub text: String,
    pub files: Vec<String>,
    /// 没有做完的原因；`text` 可能仍有做到一半的内容。
    pub error: Option<String>,
    /// 内容来自远端，或对方读过不可信内容。
    pub tainted: bool,
    /// 这一轮用了多少，远端会话不知道时为零。
    pub tokens: u64,
    /// 没有开始：对方现在是这一档，比允许的高又降不下来。
    pub raised: Option<AccessLevel>,
}

impl Reply {
    pub fn failed(error: String) -> Self {
        Self { error: Some(error), ..Default::default() }
    }
}

/// 这条消息是哪个工作流的。`step` 为空时是给主会话的进展。
#[derive(Clone, Debug)]
pub(super) struct Errand {
    pub id: String,
    pub step: Option<String>,
    pub round: u32,
}

/// 只在内存里的部分。
#[derive(Clone, Debug)]
pub(super) struct Body {
    pub text: String,
    /// 收件方这一轮不能高于这一档。
    pub level: AccessLevel,
    /// 主人在卡片上同意过的收件方档位；不能降权的会话后来调得更高时要重新确认。
    pub cleared: AccessLevel,
    /// 回复叫醒发起方时不能高于这一档：发起方正被降权处理别人的消息时，之后接着做也不能恢复到原来的权限。
    pub back: AccessLevel,
    pub tainted: bool,
    /// 距上次主人消息的第几轮自动来往。
    pub round: u32,
    pub wantReply: bool,
    /// 主人点过「投递」。
    pub delivered: bool,
    /// 提醒还没到时候。
    pub early: bool,
    /// 插进了对方正在跑的一轮，那一轮不是由这条消息引起的。
    pub joined: bool,
    pub reply: Option<Arc<Reply>>,
    /// 回复已经由 `sessionWait` 交给发起方，不用再叫醒。
    pub taken: bool,
}

impl Default for Body {
    fn default() -> Self {
        Self {
            text: String::new(),
            level: AccessLevel::Ask,
            cleared: AccessLevel::Ask,
            back: AccessLevel::Ask,
            tainted: false,
            round: 0,
            wantReply: false,
            delivered: false,
            early: false,
            joined: false,
            reply: None,
            taken: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Letter {
    pub id: String,
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<Peer>,
    pub to: Peer,
    pub excerpt: String,
    pub at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endedAt: Option<u64>,
    pub status: Status,
    /// 排队、暂停或等主人的原因，页面直接显示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// 发起方开着完全访问，没有询问就发出。
    pub full: bool,
    /// 回复对应的原消息，或任务与进展所属的工作流。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(default)]
    pub replied: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// 工作流的消息不进来往列表、不落盘，做完即去掉，状态由 `flows.rs` 管。
    #[serde(skip)]
    pub flow: Option<Errand>,
    #[serde(skip)]
    pub body: Body,
}

pub(super) fn now() -> u64 {
    chrono::Utc::now().timestamp_millis().max(0) as u64
}

pub(super) fn excerptOf(text: &str) -> String {
    let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut short: String = line.chars().take(excerptChars).collect();
    if line.chars().count() > excerptChars {
        short.push('…');
    }
    short
}

impl Letter {
    pub fn new(kind: Kind, from: Option<Peer>, to: Peer, body: Body) -> Self {
        let mut id = uuid::Uuid::new_v4().simple().to_string();
        id.truncate(12);
        Self {
            id,
            kind,
            from,
            to,
            excerpt: excerptOf(&body.text),
            at: now(),
            endedAt: None,
            status: Status::Waiting,
            reason: None,
            full: false,
            about: None,
            replied: false,
            error: None,
            flow: None,
            body,
        }
    }

    /// 写在开头的编号，在会话记录里据此找到这一轮。
    pub fn mark(&self) -> &str {
        self.about.as_deref().unwrap_or(&self.id)
    }

    fn within(&self, flow: &str) -> bool {
        self.flow.as_ref().is_some_and(|errand| errand.id == flow)
    }

    fn touches(&self, key: &str) -> bool {
        self.to.key == key || self.from.as_ref().is_some_and(|peer| peer.key == key)
    }

    pub fn isFrom(&self, key: &str) -> bool {
        self.from.as_ref().is_some_and(|peer| peer.key == key)
    }

    /// 收件方正在跑的这一轮由它引起，做完会自动交回发起方或工作流。
    pub fn returns(&self) -> bool {
        let awaited = self.flow.is_some() || (self.kind == Kind::Message && self.body.wantReply && !self.body.joined);
        self.status == Status::Running && awaited
    }

    fn end(&mut self, status: Status, error: Option<String>) {
        self.status = status;
        self.reason = None;
        self.error = error;
        self.endedAt = Some(now());
    }
}

/// 会话对，不分先后。
fn pair(a: &str, b: &str) -> (String, String) {
    if a < b { (a.to_owned(), b.to_owned()) } else { (b.to_owned(), a.to_owned()) }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Stored {
    letters: Vec<Letter>,
    /// 「之后都允许」：两个会话之间互相发消息、停止和读取都不再询问。
    allowed: BTreeSet<(String, String)>,
    /// 只允许过读取：（读的会话，被读的会话）。
    readable: BTreeSet<(String, String)>,
}

impl Stored {
    /// 落盘的一份：会话键换成应用重启后仍找得到的。
    fn lasting(&self, lasting: &Lasting) -> Self {
        let rename = |key: &str| lasting(key).unwrap_or_else(|| key.to_owned());
        let mut letters: Vec<Letter> = self.letters.iter().filter(|letter| letter.flow.is_none()).cloned().collect();
        for peer in letters.iter_mut().flat_map(|letter| letter.from.iter_mut().chain([&mut letter.to])) {
            peer.key = rename(&peer.key);
        }
        Self {
            letters,
            allowed: self.allowed.iter().map(|(a, b)| pair(&rename(a), &rename(b))).collect(),
            readable: self.readable.iter().map(|(reader, target)| (rename(reader), rename(target))).collect(),
        }
    }
}

#[derive(Default)]
struct Inner {
    stored: Stored,
    /// 会话 → 距上次主人消息已经自动来往几轮。
    rounds: HashMap<String, u32>,
    /// （发起方，收件方）→ 最近一条消息算第几轮。
    sent: HashMap<(String, String), u32>,
    /// 正在处理队列的收件方。
    workers: HashSet<String>,
    /// 正在 `sessionWait` 里等的：（会话，对方）。
    waiting: Vec<(String, String)>,
    /// 正被降权处理消息的会话。
    held: HashMap<String, AccessLevel>,
}

impl Inner {
    fn first(&self, key: &str) -> Option<Letter> {
        let waits = |letter: &&Letter| letter.to.key == key && letter.status == Status::Waiting && !letter.body.early;
        self.stored.letters.iter().find(waits).cloned()
    }

    /// 与这个会话有关的来往重新数。
    fn recount(&mut self, key: &str) {
        self.rounds.remove(key);
        self.sent.retain(|(from, to), _| from != key && to != key);
    }
}

pub(super) struct Book {
    path: PathBuf,
    inner: Mutex<Inner>,
    revision: watch::Sender<u64>,
    announce: Box<Announce>,
    lasting: Box<Lasting>,
}

/// 通知页面：哪些会话的来往有变化；刚发出、刚开始处理和刚变成要主人处理的消息另外带上，主人没开着那个会话也能提醒到。
type Announce = dyn Fn(Vec<String>, Option<&Letter>) + Send + Sync;

/// 应用重启后会话换成哪个键，不变时为空。
pub(super) type Lasting = dyn Fn(&str) -> Option<String> + Send + Sync;

/// 等回复期间登记，结束时撤掉。
pub(super) struct Waiting<'a> {
    book: &'a Book,
    edge: (String, String),
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        let mut inner = self.book.inner.lock();
        if let Some(at) = inner.waiting.iter().position(|edge| *edge == self.edge) {
            inner.waiting.swap_remove(at);
        }
    }
}

/// 沿着「谁在等谁」能不能从 `from` 走到 `to`。
fn reaches(edges: &[(String, String)], from: &str, to: &str) -> bool {
    let (mut seen, mut stack) = (HashSet::new(), vec![from]);
    while let Some(at) = stack.pop() {
        if at == to {
            return true;
        }
        if seen.insert(at) {
            stack.extend(edges.iter().filter(|(key, _)| key == at).map(|(_, target)| target.as_str()));
        }
    }
    false
}

/// 与一个会话有关的来往。
pub(super) struct Links {
    /// 旧到新。
    pub letters: Vec<Letter>,
    /// 来往过的各方，最近的在前；后一项为真时「之后都允许」有效。
    pub peers: Vec<(Peer, bool)>,
    /// 允许过但没有消息记录的会话。
    pub others: Vec<String>,
}

impl Book {
    pub fn open(
        path: PathBuf,
        announce: impl Fn(Vec<String>, Option<&Letter>) + Send + Sync + 'static,
        lasting: impl Fn(&str) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        let mut stored: Stored = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        // 上次退出时没走完的不再继续，由主人或会话重新发起。
        for letter in stored.letters.iter_mut().filter(|letter| !letter.status.ended()) {
            letter.end(Status::Cancelled, Some("Coda 应用程序退出时中断".to_owned()));
        }
        Self {
            path,
            inner: Mutex::new(Inner { stored, ..Default::default() }),
            revision: watch::Sender::new(0),
            announce: Box::new(announce),
            lasting: Box::new(lasting),
        }
    }

    pub fn watch(&self) -> watch::Receiver<u64> {
        self.revision.subscribe()
    }

    /// 落盘并通知。排队、开始这类过渡状态不用落盘：重启后一律按中断处理。
    fn saved(&self, inner: &Inner, keys: impl IntoIterator<Item = String>) {
        self.store(inner);
        self.changed(keys, None);
    }

    fn store(&self, inner: &Inner) {
        let written = serde_json::to_vec(&inner.stored.lasting(&self.lasting))
            .map_err(std::io::Error::other)
            .and_then(|bytes| writeAtomicFile(&self.path, &bytes));
        if let Err(error) = written {
            tracing::warn!(%error, "会话来往记录没有写入磁盘");
        }
    }

    /// 唤醒等待的一方并通知页面。
    fn changed(&self, keys: impl IntoIterator<Item = String>, letter: Option<&Letter>) {
        self.revision.send_modify(|revision| *revision += 1);
        let mut keys: Vec<String> = keys.into_iter().collect();
        keys.sort();
        keys.dedup();
        if !keys.is_empty() {
            (self.announce)(keys, letter);
        }
    }

    /// 改一条消息并通知两边。没有这条消息或 `edit` 返回 `None` 时不算有变化。
    fn edit<T>(&self, id: &str, edit: impl FnOnce(&mut Letter) -> Option<T>) -> Option<T> {
        let mut inner = self.inner.lock();
        let letter = inner.stored.letters.iter_mut().find(|letter| letter.id == id)?;
        let before = letter.status;
        let result = edit(letter)?;
        let keys = keysOf(letter);
        if letter.status.ended() && letter.flow.is_none() {
            self.saved(&inner, keys);
        } else {
            let asks = letter.status != before && matches!(letter.status, Status::NeedsOwner | Status::Paused);
            self.changed(keys, asks.then_some(&*letter));
        }
        Some(result)
    }

    pub fn push(&self, letter: Letter) {
        let mut inner = self.inner.lock();
        // 发起方刚好已经直接拿到这条回复。
        if letter.kind == Kind::Reply && inner.stored.letters.iter().any(|asked| Some(&asked.id) == letter.about.as_ref() && asked.body.taken) {
            return;
        }
        // 对方在这一轮里接着发出的消息，也算这次来往里的。
        if letter.body.joined {
            let known = inner.rounds.entry(letter.to.key.clone()).or_default();
            *known = letter.body.round.max(*known);
        }
        let keys = keysOf(&letter);
        inner.stored.letters.push(letter);
        let extra = inner.stored.letters.len().saturating_sub(maxLetters);
        if extra > 0 {
            let mut left = extra;
            inner.stored.letters.retain(|letter| {
                let drop = left > 0 && letter.status.ended();
                left -= usize::from(drop);
                !drop
            });
        }
        self.store(&inner);
        self.changed(keys, inner.stored.letters.last());
    }

    pub fn get(&self, id: &str) -> Option<Letter> {
        self.inner.lock().stored.letters.iter().find(|letter| letter.id == id).cloned()
    }

    /// 占住这个收件方的队列；已经有人在处理时返回假。
    pub fn claim(&self, key: &str) -> bool {
        self.inner.lock().workers.insert(key.to_owned())
    }

    /// 队首的消息。
    pub fn first(&self, key: &str) -> Option<Letter> {
        self.inner.lock().first(key)
    }

    /// 同上；没有时同时放开队列，之后新来的由新的任务处理。
    pub fn next(&self, key: &str) -> Option<Letter> {
        let mut inner = self.inner.lock();
        let next = inner.first(key);
        if next.is_none() {
            inner.workers.remove(key);
        }
        next
    }

    /// 留在队列或等主人处理，写明原因。原因没变就不惊动页面。
    pub fn keep(&self, id: &str, status: Status, reason: &str) {
        self.edit(id, |letter| {
            let same = letter.status == status && letter.reason.as_deref() == Some(reason);
            (letter.status.pending() && !same).then(|| {
                letter.status = status;
                letter.reason = Some(reason.to_owned());
            })
        });
    }

    /// 开始送达。已经被撤回时返回假。
    pub fn start(&self, id: &str) -> bool {
        let mut inner = self.inner.lock();
        let Some(letter) = inner
            .stored
            .letters
            .iter_mut()
            .find(|letter| letter.id == id && letter.status == Status::Waiting)
        else {
            return false;
        };
        letter.status = Status::Running;
        letter.reason = None;
        let (key, round, keys) = (letter.to.key.clone(), letter.body.round, keysOf(letter));
        // 工作流的轮数另外数。
        if letter.flow.is_none() {
            // 第 1 轮的消息只有主人刚说过话的会话才发得出，是另外引起的一串来往：它再往外发的重新数。
            // 不能按轮数有没有往上走判断：同时和几个会话来往时，回复的轮数本来就会重复，会一直清零、停不下来。
            let fresh = letter.kind == Kind::Message && round <= 1;
            inner.rounds.insert(key.clone(), round);
            if fresh {
                inner.sent.retain(|(from, _), _| *from != key);
            }
        }
        self.changed(keys, inner.stored.letters.iter().find(|letter| letter.id == id));
        true
    }

    /// 开始后没能送达：放回队列，或等主人处理。
    pub fn putBack(&self, id: &str, status: Status, reason: String) {
        self.edit(id, |letter| {
            (letter.status == Status::Running).then(|| {
                letter.status = status;
                letter.reason = Some(reason);
            })
        });
    }

    /// 提醒到时候了，返回要处理队列的会话。已经撤回时为空。
    pub fn due(&self, id: &str) -> Option<String> {
        self.edit(id, |letter| {
            letter.status.pending().then(|| {
                letter.body.early = false;
                letter.reason = None;
                letter.to.key.clone()
            })
        })
    }

    /// 之后收到回复时叫醒发起方。已经有回复又没人取走时返回这条消息，由调用方转交。
    pub fn wantReply(&self, id: &str) -> Option<Letter> {
        self.edit(id, |letter| {
            let missed = !letter.body.wantReply && letter.body.reply.is_some() && !letter.body.taken;
            letter.body.wantReply = true;
            missed.then(|| letter.clone())
        })
    }

    /// 收件方做完了，返回更新后的消息。
    pub fn answer(&self, id: &str, reply: Reply) -> Option<Letter> {
        let answered = self.edit(id, |letter| {
            (!letter.status.ended()).then(|| {
                let status = if reply.error.is_some() { Status::Failed } else { Status::Done };
                letter.end(status, reply.error.clone());
                letter.replied = letter.kind == Kind::Message && !reply.text.trim().is_empty();
                letter.body.reply = Some(Arc::new(reply));
                letter.clone()
            })
        })?;
        if answered.flow.is_some() {
            self.inner.lock().stored.letters.retain(|letter| letter.id != id);
        }
        Some(answered)
    }

    /// 发起方已经直接拿到回复，算它又来往了一轮。
    pub fn take(&self, id: &str) {
        let mut inner = self.inner.lock();
        let Some(letter) = inner.stored.letters.iter_mut().find(|letter| letter.id == id) else {
            return;
        };
        letter.body.taken = true;
        let (keys, round) = (keysOf(letter), letter.body.round);
        if let Some(from) = letter.from.as_ref().map(|peer| peer.key.clone()) {
            let known = inner.rounds.entry(from).or_default();
            *known = round.max(*known);
        }
        // 准备叫醒发起方的那条不用再送。
        inner
            .stored
            .letters
            .retain(|letter| !(letter.kind == Kind::Reply && letter.about.as_deref() == Some(id) && letter.status.pending()));
        self.saved(&inner, keys);
    }

    /// 主人点「投递」。
    pub fn deliver(&self, id: &str) -> Option<String> {
        self.edit(id, |letter| {
            (letter.status == Status::NeedsOwner).then(|| {
                letter.status = Status::Waiting;
                letter.reason = None;
                letter.body.delivered = true;
                letter.to.key.clone()
            })
        })
    }

    /// 主人点「继续」：放行与这个会话有关、因到上限暂停的消息，返回要处理队列的收件方。
    pub fn resume(&self, key: &str) -> Vec<String> {
        let mut inner = self.inner.lock();
        let mut keys = vec![key.to_owned()];
        let mut targets = Vec::new();
        for letter in inner.stored.letters.iter_mut() {
            if letter.status == Status::Paused && letter.touches(key) {
                letter.status = Status::Waiting;
                letter.reason = None;
                letter.body.round = 1;
                keys.extend(keysOf(letter));
                targets.push(letter.to.key.clone());
            }
        }
        inner.recount(key);
        self.changed(keys, None);
        targets
    }

    /// 撤回还没送达的消息。
    pub fn cancel(&self, id: &str) -> bool {
        self.edit(id, |letter| (letter.flow.is_none() && letter.status.pending()).then(|| letter.end(Status::Cancelled, None))).is_some()
    }

    /// 撤回一个工作流还没送达的消息，返回它们各是哪一步的。
    pub fn recall(&self, flow: &str) -> Vec<String> {
        let mut steps = Vec::new();
        self.inner.lock().stored.letters.retain(|letter| {
            let drop = letter.within(flow) && letter.status.pending();
            if drop {
                steps.extend(letter.flow.as_ref().and_then(|errand| errand.step.clone()));
            }
            !drop
        });
        steps
    }

    /// 一个工作流正在跑的各步。
    pub fn errands(&self, flow: &str) -> Vec<Letter> {
        let inner = self.inner.lock();
        let running = |letter: &&Letter| letter.within(flow) && letter.kind == Kind::Task && letter.status == Status::Running;
        inner.stored.letters.iter().filter(running).cloned().collect()
    }

    /// 消息正在处理的步骤，所有工作流一起算。
    pub fn working(&self) -> Vec<Errand> {
        let inner = self.inner.lock();
        inner.stored.letters.iter().filter(|letter| letter.status == Status::Running).filter_map(|letter| letter.flow.clone()).collect()
    }

    /// 给主会话的进展还没送到。
    pub fn reporting(&self, flow: &str) -> bool {
        let inner = self.inner.lock();
        inner.stored.letters.iter().any(|letter| letter.within(flow) && letter.kind == Kind::Report && letter.status.pending())
    }

    /// 撤回一方发给另一方、还没送达的消息；正在处理的那条不再用回复叫醒发起方。
    pub fn withdraw(&self, from: &str, to: &str) -> usize {
        self.unwant(|letter| letter.isFrom(from) && letter.to.key == to);
        self.cancelWhere(|letter| letter.isFrom(from) && letter.to.key == to, None)
    }

    /// 主人停止了这个会话：之后不再被回复和提醒叫醒，已经送出的消息照常处理。
    pub fn ownerStopped(&self, key: &str) {
        self.unwant(|letter| letter.isFrom(key));
        self.cancelWhere(|letter| letter.to.key == key && letter.kind != Kind::Message, Some("会话已停止"));
    }

    fn unwant(&self, matches: impl Fn(&Letter) -> bool) {
        for letter in self.inner.lock().stored.letters.iter_mut().filter(|letter| !letter.status.ended() && matches(letter)) {
            letter.body.wantReply = false;
        }
    }

    fn cancelWhere(&self, matches: impl Fn(&Letter) -> bool, error: Option<&str>) -> usize {
        let mut inner = self.inner.lock();
        let mut keys = Vec::new();
        let mut count = 0;
        // 工作流的消息由工作流自己撤回。
        for letter in inner.stored.letters.iter_mut().filter(|letter| letter.flow.is_none() && letter.status.pending() && matches(letter)) {
            letter.end(Status::Cancelled, error.map(str::to_owned));
            keys.extend(keysOf(letter));
            count += 1;
        }
        if count > 0 {
            self.saved(&inner, keys);
        }
        count
    }

    /// `to` 正在跑的一轮由 `from` 的消息引起。
    pub fn serving(&self, from: &str, to: &str) -> bool {
        self.inner
            .lock()
            .stored
            .letters
            .iter()
            .any(|letter| {
                letter.status == Status::Running
                    && matches!(letter.kind, Kind::Message | Kind::Task)
                    && !letter.body.joined
                    && letter.isFrom(from)
                    && letter.to.key == to
            })
    }

    pub fn allowed(&self, a: &str, b: &str) -> bool {
        self.inner.lock().stored.allowed.contains(&pair(a, b))
    }

    pub fn readable(&self, reader: &str, target: &str) -> bool {
        let inner = self.inner.lock();
        inner.stored.allowed.contains(&pair(reader, target))
            || inner.stored.readable.contains(&(reader.to_owned(), target.to_owned()))
    }

    pub fn allow(&self, a: &str, b: &str) {
        let mut inner = self.inner.lock();
        inner.stored.allowed.insert(pair(a, b));
        self.saved(&inner, [a.to_owned(), b.to_owned()]);
    }

    pub fn allowRead(&self, reader: &str, target: &str) {
        let mut inner = self.inner.lock();
        inner.stored.readable.insert((reader.to_owned(), target.to_owned()));
        self.saved(&inner, [reader.to_owned(), target.to_owned()]);
    }

    pub fn revoke(&self, a: &str, b: &str) {
        let mut inner = self.inner.lock();
        inner.stored.allowed.remove(&pair(a, b));
        inner.stored.readable.retain(|(x, y)| pair(x, y) != pair(a, b));
        self.saved(&inner, [a.to_owned(), b.to_owned()]);
    }

    /// 会话自动来往到第几轮了。
    pub fn round(&self, key: &str) -> u32 {
        self.inner.lock().rounds.get(key).copied().unwrap_or(0)
    }

    /// `from` 发给 `to` 的下一条消息算第几轮。不等回复、在同一轮里反复发给同一个会话，也一样往上数。
    pub fn nextRound(&self, from: &str, to: &str) -> u32 {
        let mut inner = self.inner.lock();
        let known = inner.rounds.get(from).copied().unwrap_or(0);
        let last = inner.sent.entry((from.to_owned(), to.to_owned())).or_default();
        *last = known.max(*last) + 1;
        *last
    }

    /// 主人在会话里说话了：轮数重新数，还在路上的也算新的。
    pub fn ownerSpoke(&self, key: &str) {
        let mut inner = self.inner.lock();
        inner.recount(key);
        for letter in inner.stored.letters.iter_mut().filter(|letter| !letter.status.ended() && letter.touches(key)) {
            letter.body.round = 0;
        }
    }

    /// 会话被移除：允许过的失效，没送达的撤回。
    pub fn forget(&self, key: &str) {
        self.cancelWhere(|letter| letter.touches(key), Some("会话已移除"));
        let mut inner = self.inner.lock();
        inner.recount(key);
        let before = inner.stored.allowed.len() + inner.stored.readable.len();
        inner.stored.allowed.retain(|(a, b)| a != key && b != key);
        inner.stored.readable.retain(|(a, b)| a != key && b != key);
        if before != inner.stored.allowed.len() + inner.stored.readable.len() {
            self.saved(&inner, [key.to_owned()]);
        }
    }

    /// 登记「正在等 `target` 回复」。对方直接或间接也在等自己时返回 `None`，否则会一直等下去。
    pub fn waiting(&self, key: &str, target: &str) -> Option<Waiting<'_>> {
        let mut inner = self.inner.lock();
        if reaches(&inner.waiting, target, key) {
            return None;
        }
        let edge = (key.to_owned(), target.to_owned());
        inner.waiting.push(edge.clone());
        Some(Waiting { book: self, edge })
    }

    /// 会话处理消息期间降到了哪一档；恢复后传空。
    pub fn setHeld(&self, key: &str, level: Option<AccessLevel>) {
        let mut inner = self.inner.lock();
        match level {
            Some(level) => inner.held.insert(key.to_owned(), level),
            None => inner.held.remove(key),
        };
    }

    pub fn held(&self, key: &str) -> Option<AccessLevel> {
        self.inner.lock().held.get(key).copied()
    }

    pub fn links(&self, key: &str) -> Links {
        let inner = self.inner.lock();
        let mut others: BTreeSet<&str> = inner
            .stored
            .allowed
            .iter()
            .filter_map(|(a, b)| if a == key { Some(b) } else { (b == key).then_some(a) })
            .chain(inner.stored.readable.iter().filter(|(reader, _)| reader == key).map(|(_, target)| target))
            .map(String::as_str)
            .collect();
        let letters: Vec<&Letter> = inner.stored.letters.iter().filter(|letter| letter.flow.is_none() && letter.touches(key)).collect();
        let mut seen = HashSet::new();
        let mut peers = Vec::new();
        for letter in letters.iter().rev() {
            let other = if letter.to.key == key { letter.from.as_ref() } else { Some(&letter.to) };
            if let Some(other) = other.filter(|other| seen.insert(other.key.as_str())) {
                peers.push((other.clone(), others.remove(other.key.as_str())));
            }
        }
        Links {
            letters: letters[letters.len().saturating_sub(maxListed)..].iter().map(|letter| (*letter).clone()).collect(),
            peers,
            others: others.into_iter().map(str::to_owned).collect(),
        }
    }
}

fn keysOf(letter: &Letter) -> Vec<String> {
    letter.from.iter().chain([&letter.to]).map(|peer| peer.key.clone()).collect()
}
