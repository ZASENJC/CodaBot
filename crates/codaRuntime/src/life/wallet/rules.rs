//! 规则只比较已登记字段。索引用包含条件缩小候选，最终判断和单笔预览共用同一逻辑。
use super::{LifeEntry, LifeWallet, Result, TurnError};
use chrono::{Local, TimeZone};
use coda_contracts::{LifeWalletCondition, LifeWalletGroup};

pub(super) const endOfTime: i64 = 4_102_444_800_000;
const maxCents: i64 = 999_999_999_999;
const textFields: &[&str] = &[
    "kind",
    "direction",
    "account",
    "category",
    "categoryId",
    "subcategory",
    "merchant",
    "counterparty",
    "purpose",
    "channel",
    "tag",
];

fn invalid() -> TurnError {
    TurnError::bad("请核对钱包条件的字段、运算符和取值范围")
}

fn checkCondition(condition: &mut LifeWalletCondition) -> Result<()> {
    if matches!(condition.field.as_str(), "cents" | "at") {
        let date = condition.field == "at";
        let floor = if date { 0 } else { 1 };
        let ceiling = if date { endOfTime } else { maxCents };
        let min = condition.min.unwrap_or(floor);
        let max = condition.max.unwrap_or(ceiling);
        if condition.op != "range"
            || condition.value.is_some()
            || condition.min.is_none() && condition.max.is_none()
            || min < floor
            || max > ceiling
            || min > max
            || date && min == max
        {
            return Err(invalid());
        }
        return Ok(());
    }
    let value = condition.value.as_mut().ok_or_else(invalid)?;
    *value = value.trim().to_owned();
    if !textFields.contains(&condition.field.as_str())
        || !matches!(condition.op.as_str(), "eq" | "contains")
        || condition.min.is_some()
        || condition.max.is_some()
        || value.is_empty()
        || value.chars().count() > 160
        || value.chars().any(char::is_control)
    {
        return Err(invalid());
    }
    Ok(())
}

fn checkGroups(wallet: &mut LifeWallet) -> Result<()> {
    // ACT: 两层布尔组合，最多 32 组共 64 个条件。扩大前同步工具声明和索引开销上限。
    if !matches!(wallet.mode.as_str(), "all" | "any")
        || wallet.include.len() + wallet.exclude.len() > 32
    {
        return Err(invalid());
    }
    let mut total = 0;
    for group in wallet.include.iter_mut().chain(&mut wallet.exclude) {
        total += group.conditions.len();
        if !matches!(group.mode.as_str(), "all" | "any")
            || group.conditions.is_empty()
            || total > 64
        {
            return Err(invalid());
        }
        for condition in &mut group.conditions {
            checkCondition(condition)?;
        }
    }
    Ok(())
}

pub(in crate::life) fn normalize(
    wallet: &mut LifeWallet,
    old: Option<&LifeWallet>,
    now: i64,
) -> Result<()> {
    wallet.name = wallet.name.trim().to_owned();
    if wallet.name.is_empty()
        || wallet.name.chars().count() > 80
        || wallet.name.chars().any(char::is_control)
        || wallet.name == "主钱包"
    {
        return Err(TurnError::bad("请填写有效的子钱包名称，最多 80 字"));
    }
    checkGroups(wallet)?;
    wallet.updated_at = old.and_then(|row| row.updated_at);
    // 编辑其他条件时沿用保存过的绝对时刻，即使设备时区已改变。
    if let Some(previous) = old
        && previous.scope == wallet.scope
        && (previous.start == wallet.start || wallet.scope == "now" && wallet.start.is_none())
    {
        wallet.start = previous.start;
        wallet.time_zone = previous.time_zone.clone();
        return Ok(());
    }
    let boundary = match wallet.scope.as_str() {
        "all" => {
            wallet.start = None;
            wallet.time_zone = None;
            return Ok(());
        }
        "now" => now,
        "date" => {
            let start = wallet
                .start
                .filter(|ms| (0..endOfTime).contains(ms))
                .ok_or_else(|| TurnError::bad("请选择开始日期"))?;
            // 跨夏令时的午夜按本机当天第一个可表示的时刻计算。
            let day = Local
                .timestamp_millis_opt(start)
                .single()
                .ok_or_else(invalid)?;
            let before = Local
                .timestamp_millis_opt(start - 1)
                .single()
                .ok_or_else(invalid)?;
            if day.date_naive() == before.date_naive() {
                return Err(TurnError::bad("起始时刻须为本机所选日期零点"));
            }
            start
        }
        _ => return Err(TurnError::bad("请选择全部历史、指定日期起或仅从现在开始")),
    };
    wallet.start = Some(boundary);
    wallet.time_zone = Some(iana_time_zone::get_timezone().unwrap_or_else(|_| {
        Local
            .timestamp_millis_opt(boundary)
            .single()
            .map(|date| date.format("UTC%:z").to_string())
            .unwrap_or_default()
    }));
    Ok(())
}

fn values<'a>(entry: &'a LifeEntry, field: &str) -> &'a [String] {
    match field {
        "kind" => std::slice::from_ref(&entry.kind),
        "direction" => std::slice::from_ref(entry.direction.as_ref().unwrap_or(&entry.kind)),
        "account" => entry.account.as_slice(),
        "category" => entry.category.as_slice(),
        "categoryId" => entry.category_id.as_slice(),
        "subcategory" => entry.subcategory.as_slice(),
        "merchant" => entry.merchant.as_slice(),
        "counterparty" => entry.counterparty.as_slice(),
        "purpose" => entry.purpose.as_slice(),
        "channel" => entry.channel.as_slice(),
        "tag" => &entry.tags,
        _ => &[],
    }
}

fn matches(entry: &LifeEntry, at: i64, condition: &LifeWalletCondition) -> bool {
    match condition.field.as_str() {
        "at" => (condition.min.unwrap_or(0)..condition.max.unwrap_or(endOfTime)).contains(&at),
        "cents" => entry.cents.is_some_and(|value| {
            (condition.min.unwrap_or(1)..=condition.max.unwrap_or(maxCents)).contains(&value)
        }),
        _ => {
            let Some(value) = condition.value.as_deref() else {
                return false;
            };
            let target = value.to_lowercase();
            values(entry, &condition.field).iter().any(|text| {
                let normalized = text.trim().to_lowercase();
                match condition.op.as_str() {
                    "eq" => normalized == target,
                    "contains" => normalized.contains(&target),
                    _ => false,
                }
            })
        }
    }
}

fn groupMatches(entry: &LifeEntry, at: i64, group: &LifeWalletGroup) -> bool {
    let mut checks = group
        .conditions
        .iter()
        .map(|condition| matches(entry, at, condition));
    match group.mode.as_str() {
        "all" => checks.all(|matched| matched),
        "any" => checks.any(|matched| matched),
        _ => false,
    }
}

pub(super) enum Decision {
    Disabled,
    Earlier,
    Excluded(usize),
    All,
    Included(usize),
    Miss,
}

impl Decision {
    pub fn included(&self) -> bool {
        matches!(self, Self::All | Self::Included(_))
    }

    pub fn reason(&self) -> String {
        match self {
            Self::Disabled => "自动规则已停用".into(),
            Self::Earlier => "早于自动关联起始时间".into(),
            Self::Excluded(index) => format!("命中第 {index} 组排除条件"),
            Self::All => "满足全部包含条件组".into(),
            Self::Included(index) => format!("命中第 {index} 组包含条件"),
            Self::Miss => "未命中包含条件".into(),
        }
    }
}

pub(super) fn decision(wallet: &LifeWallet, entry: &LifeEntry) -> Decision {
    decisionAt(wallet, entry, entry.at)
}

pub(super) fn decisionAt(wallet: &LifeWallet, entry: &LifeEntry, at: i64) -> Decision {
    if !wallet.enabled {
        return Decision::Disabled;
    }
    if at < wallet.start.unwrap_or(0) {
        return Decision::Earlier;
    }
    if let Some(index) = wallet
        .exclude
        .iter()
        .position(|group| groupMatches(entry, at, group))
    {
        return Decision::Excluded(index + 1);
    }
    let mut groups = wallet.include.iter();
    if wallet.mode == "all"
        && !wallet.include.is_empty()
        && groups.all(|group| groupMatches(entry, at, group))
    {
        return Decision::All;
    }
    if wallet.mode == "any"
        && let Some(index) = groups.position(|group| groupMatches(entry, at, group))
    {
        return Decision::Included(index + 1);
    }
    Decision::Miss
}

fn key(field: &str, value: &str) -> String {
    format!("{field}:{}", value.trim().to_lowercase())
}

pub(super) fn lookup(entry: &LifeEntry) -> Vec<String> {
    let mut keys = vec![String::new()];
    for field in textFields {
        let texts = values(entry, field);
        if !texts.is_empty() {
            keys.push(key(field, ""));
            keys.extend(texts.iter().map(|text| key(field, text)));
        }
    }
    keys
}

// all 组合并区间并选一个必要文本条件。any 组为每个分支保留候选。
#[derive(Eq, Ord, PartialOrd, PartialEq)]
pub(super) struct Hint {
    pub key: String,
    pub since: i64,
    pub until: i64,
    pub low: i64,
    pub high: i64,
}

impl Hint {
    fn new(wallet: &LifeWallet) -> Self {
        Self {
            key: String::new(),
            since: wallet.start.unwrap_or(0),
            until: endOfTime,
            low: 1,
            high: maxCents,
        }
    }

    fn constrain(&mut self, condition: &LifeWalletCondition) {
        match condition.field.as_str() {
            "at" => {
                self.since = self.since.max(condition.min.unwrap_or(0));
                self.until = self.until.min(condition.max.unwrap_or(endOfTime));
            }
            "cents" => {
                self.low = self.low.max(condition.min.unwrap_or(1));
                self.high = self.high.min(condition.max.unwrap_or(maxCents));
            }
            field if condition.op == "eq" => {
                self.key = key(field, condition.value.as_deref().unwrap_or_default());
            }
            field if self.key.is_empty() => self.key = key(field, ""),
            _ => (),
        }
    }
}

pub(super) fn hints(wallet: &LifeWallet) -> Vec<Hint> {
    if !wallet.enabled {
        return Vec::new();
    }
    let mut hints = Vec::new();
    for group in &wallet.include {
        if group.mode == "all" {
            let mut hint = Hint::new(wallet);
            for condition in &group.conditions {
                hint.constrain(condition);
            }
            hints.push(hint);
        } else {
            for condition in &group.conditions {
                let mut hint = Hint::new(wallet);
                hint.constrain(condition);
                hints.push(hint);
            }
        }
    }
    hints.sort();
    hints.dedup();
    hints
}
