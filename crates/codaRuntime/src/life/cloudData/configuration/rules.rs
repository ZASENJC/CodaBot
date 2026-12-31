use super::*;
use coda_contracts::LifeWalletCondition;

fn historyKey(key: &str) -> Result<(&str, i64)> {
    let (id, at) = key.split_once(':').ok_or_else(invalid)?;
    Ok((id, at.parse().map_err(|_| invalid())?))
}

fn load(db: &Connection, kind: Kind, key: &str) -> Result<Option<LifeWallet>> {
    let definition = if kind == Kind::History {
        let (id, at) = historyKey(key)?;
        db.query_row(
            "SELECT definition FROM lifeWalletHistory WHERE walletId=? AND json_extract(definition,'$.updatedAt')=?",
            params![id, at], |r| r.get::<_, String>(0),
        )
    } else {
        db.query_row(
            "SELECT definition FROM lifeWallets WHERE id=?",
            [key],
            |r| r.get::<_, String>(0),
        )
    };
    definition
        .optional()
        .map_err(error)?
        .map(|s| decode(s.as_bytes()))
        .transpose()
}

// 单独修改归属也会更新本机钱包的乐观锁。规则版本只在真正保存规则时变化。
pub(in crate::life::cloudData) fn rememberVersion(
    db: &Connection,
    kind: Kind,
    key: &str,
) -> Result<()> {
    if let Some(rule) = load(db, kind, key)? {
        db.execute(
            "INSERT INTO lifeCloudRuleVersions(walletId,at,revision) VALUES(?,?,?) ON CONFLICT DO NOTHING",
            params![
                required(&rule.id)?,
                rule.updated_at.ok_or_else(invalid)?,
                required(&rule.revision)?
            ],
        )
        .map_err(error)?;
    }
    Ok(())
}

pub(super) fn project(db: &Connection, kind: Kind, key: &str) -> Result<Option<Vec<u8>>> {
    let Some(mut rule) = load(db, kind, key)? else {
        return Ok(None);
    };
    let (revision, originalName) = db
        .query_row(
            "SELECT revision,originalName FROM lifeCloudRuleVersions WHERE walletId=? AND at=?",
            params![rule.id, rule.updated_at],
            |r| Ok((r.get(0)?, r.get::<_, Option<String>>(1)?)),
        )
        .map_err(error)?;
    rule.revision = Some(revision);
    if let Some(name) = originalName {
        rule.name = name;
    }
    encode(&rule).map(Some)
}

pub(super) fn details(db: &Connection, kind: Kind, key: &str) -> Result<Vec<String>> {
    let rule = load(db, kind, key)?.ok_or_else(stale)?;
    let suffix = if kind == Kind::History {
        "历史规则"
    } else {
        "规则"
    };
    let range = if let Some(start) = rule.start {
        let time = chrono::DateTime::from_timestamp_millis(start).ok_or_else(invalid)?;
        format!(
            "{} 起（{}）",
            time.to_rfc3339(),
            rule.time_zone.as_deref().unwrap_or_default()
        )
    } else {
        "全部历史".to_owned()
    };
    let mut lines = vec![format!("{} · {suffix} · {range}", rule.name)];
    for condition in rule
        .include
        .iter()
        .chain(&rule.exclude)
        .flat_map(|g| &g.conditions)
    {
        if let Some(text) = describe(condition) {
            lines.push(format!("{} · {suffix} · {text}", rule.name));
        }
    }
    Ok(lines)
}

pub(in crate::life::cloudData) fn describe(condition: &LifeWalletCondition) -> Option<String> {
    let field = match condition.field.as_str() {
        "kind" => "交易类型",
        "direction" => "收付方向",
        "account" => "账户",
        "counterparty" => "交易对方",
        "merchant" => "商户",
        "purpose" => "用途",
        "channel" => "渠道",
        "tag" => "标签",
        "category" | "subcategory" | "categoryId" => "分类",
        "cents" => "金额（分）",
        "at" => "时间（毫秒）",
        _ => return None,
    };
    if let Some(value) = &condition.value {
        return Some(format!("{field}：{value}"));
    }
    let bound = |n: Option<i64>| n.map_or_else(|| "不限".to_owned(), |n| n.to_string());
    Some(format!("{field}：{} 至 {}", bound(condition.min), bound(condition.max)))
}

fn check(rule: &mut LifeWallet, kind: Kind, item: &Item) -> Result<()> {
    let id = required(&rule.id)?;
    required(&rule.revision)?;
    let at = rule
        .updated_at
        .filter(|at| (0..4_102_444_800_000).contains(at))
        .ok_or_else(invalid)?;
    let key = if kind == Kind::History {
        format!("{id}:{at}")
    } else {
        id.to_owned()
    };
    if kind.id(&key) != item.id {
        return Err(invalid());
    }
    match rule.scope.as_str() {
        "all" if rule.start.is_none() && rule.time_zone.is_none() => {}
        "date" | "now"
            if rule
                .start
                .is_some_and(|ms| (0..4_102_444_800_000).contains(&ms))
                && rule.time_zone.as_deref().is_some_and(|name| {
                    text(name, 128)
                        && !name.contains("..")
                        && !name.starts_with('/')
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_+-/:.".contains(&b))
                }) => {}
        _ => return Err(invalid()),
    }
    // 使用已保存边界分支复用字段、组数、运算符和金额限制，跨时区不重算原设备的零点。
    let saved = rule.clone();
    wallet::rules::normalize(rule, Some(&saved), at)
}

/// 历史规则能否接收。子钱包不在本机，或本机当前用的正是这个版本时，先等子钱包对齐。
pub(in crate::life::cloudData) fn attached(db: &Connection, bytes: &[u8]) -> Result<bool> {
    let rule: LifeWallet = decode(bytes)?;
    Ok(load(db, Kind::Wallet, required(&rule.id)?)?
        .is_some_and(|current| current.updated_at != rule.updated_at))
}

fn storeHistory(db: &Connection, key: &str, rule: &LifeWallet) -> Result<()> {
    let id = required(&rule.id)?;
    let at = rule.updated_at.ok_or_else(invalid)?;
    let current = load(db, Kind::Wallet, id)?.ok_or_else(stale)?;
    if current.updated_at == Some(at) {
        return Err(stale());
    }
    if let Some(existing) = project(db, Kind::History, key)? {
        if existing != encode(rule)? {
            return Err(stale());
        }
        return Ok(());
    }
    // 协议按哈希排序，业务历史按保存先后排列。只挪动同一钱包晚于新版本的记录。
    let mut stmt = db.prepare(
        "SELECT seq,definition FROM lifeWalletHistory WHERE walletId=? AND seq>?
         AND json_extract(definition,'$.updatedAt')>? ORDER BY seq LIMIT 1",
    ).map_err(error)?;
    let mut cursor = 0_i64;
    let mut next = serde_json::to_string(rule).map_err(|_| serviceError())?;
    while let Some((seq, text)) = stmt.query_row(params![id, cursor, at], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
    }).optional().map_err(error)? {
        db.execute(
            "UPDATE lifeWalletHistory SET definition=? WHERE seq=?",
            params![next, seq],
        )
        .map_err(error)?;
        cursor = seq;
        next = text;
    }
    db.execute(
        "INSERT INTO lifeWalletHistory(walletId,definition) VALUES(?,?)",
        params![id, next],
    )
    .map_err(error)?;
    Ok(())
}

// 不同设备独立创建的同名钱包各自保留。只给冲突的本机显示名加后缀，
// 云端投影和历史记录沿用原名，直到本人再次保存规则。
fn localName(db: &Connection, id: &str, name: &str) -> Result<String> {
    let mut query = db.prepare(
        "SELECT EXISTS(SELECT 1 FROM lifeWallets WHERE nameKey=? AND id<>?)",
    ).map_err(error)?;
    let mut candidate = name.to_owned();
    let mut number = 1_u64;
    while query.query_row(params![candidate.to_lowercase(), id], |r| r.get::<_, bool>(0)).map_err(error)? {
        number += 1;
        let suffix = format!("（{number}）");
        candidate = name.chars().take(80 - suffix.chars().count()).collect();
        candidate.push_str(&suffix);
    }
    Ok(candidate)
}

pub(super) fn apply(db: &Connection, kind: Kind, item: &Item, mut rule: LifeWallet) -> Result<()> {
    check(&mut rule, kind, item)?;
    let id = required(&rule.id)?.to_owned();
    let at = rule.updated_at.ok_or_else(invalid)?;
    if kind == Kind::History {
        return storeHistory(db, &format!("{id}:{at}"), &rule);
    }
    if let Some(old) = load(db, kind, &id)?
        && (old.updated_at == Some(at) || old.revision == rule.revision)
    {
        if project(db, kind, &id)? == Some(encode(&rule)?) {
            return Ok(());
        }
        return Err(stale());
    }
    let reused: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM lifeCloudRuleVersions
         WHERE walletId=? AND (at=? OR revision=?))",
        params![id, at, rule.revision], |r| r.get(0),
    ).map_err(error)?;
    if reused {
        // 本人选回了以前用过的版本。从历史里取出它，现在的版本随后转入历史。
        let key = format!("{id}:{at}");
        if project(db, Kind::History, &key)? != Some(encode(&rule)?) {
            return Err(stale());
        }
        remove(db, Kind::History, &key)?;
    }
    let display = localName(db, &id, &rule.name)?;
    if display != rule.name {
        db.execute(
            "INSERT INTO lifeCloudRuleVersions(walletId,at,revision,originalName) VALUES(?,?,?,?)",
            params![id, at, rule.revision, rule.name],
        ).map_err(error)?;
        rule.name = display;
    }
    let ids = wallet::views::automatic(db, &rule, None)?;
    let version = rule.revision.clone();
    wallet::views::publish(db, &mut rule, &ids, at, None)?;
    rule.revision = version;
    saveDefinition(db, &rule)
}

fn saveDefinition(db: &Connection, rule: &LifeWallet) -> Result<()> {
    let definition = serde_json::to_string(rule).map_err(|_| serviceError())?;
    db.execute(
        "UPDATE lifeWallets SET definition=? WHERE id=?",
        params![definition, rule.id],
    )
    .map_err(error)?;
    db.execute("UPDATE lifeWalletState SET generation=randomblob(32)", [])
        .map_err(error)?;
    Ok(())
}

pub(super) fn remove(db: &Connection, kind: Kind, key: &str) -> Result<()> {
    if kind == Kind::History {
        let (id, at) = historyKey(key)?;
        db.execute(
            "DELETE FROM lifeWalletHistory WHERE walletId=? AND json_extract(definition,'$.updatedAt')=?",
            params![id, at],
        ).map_err(error)?;
        db.execute(
            "DELETE FROM lifeCloudRuleVersions WHERE walletId=? AND at=?",
            params![id, at],
        )
        .map_err(error)?;
        return Ok(());
    }
    wallet::remove(db, &load(db, kind, key)?.ok_or_else(stale)?)
}

pub(in crate::life::cloudData) fn suspend(db: &Connection, key: &str) -> Result<()> {
    db.execute("DELETE FROM lifeWalletHints WHERE walletId=?", [key])
        .map_err(error)?;
    db.execute(
        "DELETE FROM lifeWalletLinks WHERE walletId=? AND choice='auto'",
        [key],
    )
    .map_err(error)?;
    Ok(())
}

fn held(db: &Connection, kind: Kind, key: &str) -> Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM lifeCloudPaused WHERE kind=? AND localKey=?)",
        [kind.name(), key],
        |row| row.get(0),
    )
    .map_err(error)
}

pub(in crate::life::cloudData) fn conflict(
    db: &Connection,
    owner: &str,
    kind: Kind,
    key: &str,
    paused: bool,
) -> Result<()> {
    let before = held(db, kind, key)?;
    let sql = if paused {
        "INSERT INTO lifeCloudPaused(kind,localKey,owner) VALUES(?,?,?) ON CONFLICT DO NOTHING"
    } else {
        "DELETE FROM lifeCloudPaused WHERE kind=? AND localKey=? AND owner=?"
    };
    db.execute(sql, [kind.name(), key, owner]).map_err(error)?;
    let after = held(db, kind, key)?;
    if kind != Kind::Wallet || before == after {
        return Ok(());
    }
    // 暂停的是自动匹配。本人保存的 enabled、规则修订和手动归属仍按原值投影。
    if after {
        suspend(db, key)?;
    } else if let Some(rule) = load(db, kind, key)? {
        let ids = wallet::views::automatic(db, &rule, None)?;
        wallet::views::replaceAutomatic(db, &rule, &ids, None)?;
    }
    db.execute("UPDATE lifeWalletState SET generation=randomblob(32)", [])
        .map_err(error)?;
    Ok(())
}
