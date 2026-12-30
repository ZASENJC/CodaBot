use super::{
    Access, Connection, LifeCategory, LifeCommand, LifeEntry, LifeResult, OptionalExtension,
    Result, TurnError, day, error, isTransfer, newId, normalize, params, resolve, suggestions,
    valid,
};
use coda_contracts::{LifePreference, LifePreferencePreview};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::life) enum Feedback {
    Update,
    Confirm,
    Remember,
    Undo,
}

pub(super) fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS lifeLearning(
            domain TEXT PRIMARY KEY,enabled INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS lifePreferences(
            id TEXT PRIMARY KEY,domain TEXT NOT NULL,subject TEXT NOT NULL,scene TEXT NOT NULL,
            direction TEXT NOT NULL,categoryId TEXT,value TEXT,tier TEXT NOT NULL,
            hits INTEGER NOT NULL,lastUsed INTEGER NOT NULL
         );
         CREATE UNIQUE INDEX IF NOT EXISTS lifePreferenceKey
            ON lifePreferences(domain,subject,scene,direction,(tier='fixed'));
         CREATE INDEX IF NOT EXISTS lifePreferenceAge ON lifePreferences(tier,lastUsed,id);
         CREATE INDEX IF NOT EXISTS lifePreferenceList ON lifePreferences(domain,lastUsed DESC,id);
         CREATE TABLE IF NOT EXISTS lifeFeedback(
            entryId TEXT NOT NULL,revision TEXT NOT NULL,active INTEGER NOT NULL,
            domain TEXT NOT NULL,
            transactionKey TEXT NOT NULL,parentId TEXT NOT NULL,categoryId TEXT NOT NULL,
            purpose TEXT NOT NULL,preferenceId TEXT,used INTEGER NOT NULL,replacedBy TEXT,
            PRIMARY KEY(entryId,active)
         );
         CREATE UNIQUE INDEX IF NOT EXISTS lifeFeedbackTransaction
            ON lifeFeedback(transactionKey) WHERE active=1;
         CREATE INDEX IF NOT EXISTS lifeFeedbackVotes ON lifeFeedback(preferenceId,active,used DESC);
         CREATE INDEX IF NOT EXISTS lifeFeedbackPurpose ON lifeFeedback(parentId,purpose,active);
         CREATE INDEX IF NOT EXISTS lifeFeedbackCategory ON lifeFeedback(categoryId,active);",
    ).map_err(error)?;
    db.execute_batch(
        "CREATE INDEX IF NOT EXISTS lifeFeedbackDomain ON lifeFeedback(domain,active,entryId);",
    )
    .map_err(error)
}

pub(super) fn clearLocal(db: &Connection) -> Result<()> {
    *clearGrant.lock() = None;
    db.execute_batch(
        "DELETE FROM lifeFeedback;
         DELETE FROM lifePreferences;
         DELETE FROM lifeLearning;",
    )
    .map_err(error)
}

fn enabled(db: &Connection, domain: &str) -> Result<bool> {
    Ok(db
        .query_row(
            "SELECT enabled FROM lifeLearning WHERE domain=?1",
            [domain],
            |row| row.get(0),
        )
        .optional()
        .map_err(error)?
        .unwrap_or(true))
}

// 只采纳短用途。整页识别文本、账户、金额和凭证始终由主账保管。
pub(in crate::life) fn specific(key: &str) -> bool {
    valid(key, 100)
        && !key.contains(['¥', '￥', '$'])
        && !["订单号", "交易号", "流水号", "交易单号", "实付金额"]
            .iter()
            .any(|label| key.contains(label))
        && key.chars().any(char::is_alphabetic)
        && !matches!(
            key,
            "交易"
                | "消费"
                | "收入"
                | "支出"
                | "支付"
                | "付款"
                | "收款"
                | "其他"
                | "其他用途"
                | "转账"
                | "转入"
                | "转出"
                | "汇款"
                | "待分类"
                | "待确认"
                | "未知"
                | "无"
                | "转账付款"
                | "转账收款"
                | "转账备注"
                | "转账说明"
                | "转账成功"
                | "个人转账"
                | "微信转账"
                | "支付宝转账"
                | "对方已收款"
                | "收到转账"
                | "收款成功"
                | "未填写"
                | "付款成功"
                | "支付成功"
                | "交易成功"
        )
}

pub(super) fn purpose(entry: &LifeEntry) -> Option<String> {
    let value = entry.purpose.as_deref().or_else(|| {
        (!isTransfer(entry)
            && entry.merchant.as_ref() != Some(&entry.title)
            && valid(&entry.title, 48))
        .then_some(entry.title.as_str())
    })?;
    let key = normalize(value);
    specific(&key).then_some(key)
}

pub(in crate::life) fn subjectKey(subject: &str) -> String {
    // 对方标识精确匹配，保留大小写和内部空格。
    subject.trim().nfc().collect()
}

struct Context {
    domain: &'static str,
    subject: String,
    scene: String,
    direction: String,
}

fn context(entry: &LifeEntry, transfer: bool) -> Option<Context> {
    let (domain, subject, direction) = if transfer {
        (
            "transfer",
            entry.counterparty.as_deref()?,
            super::flowKind(entry.direction.as_deref()?),
        )
    } else {
        ("ledger", entry.merchant.as_deref()?, entry.kind.as_str())
    };
    let subject = subjectKey(subject);
    let scene = purpose(entry)?;
    if !valid(&subject, 100) || !matches!(direction, "expense" | "income") {
        return None;
    }
    if transfer
        && (scene == normalize(&subject)
            || matches!(subject.as_str(), "未知" | "对方" | "收款人" | "付款人" | "好友")
            || subject.contains(['*', '＊', '…']))
    {
        return None;
    }
    Some(Context {
        domain,
        subject,
        scene,
        direction: direction.into(),
    })
}

pub(super) fn matched(
    db: &Connection,
    entry: &LifeEntry,
    transfer: bool,
) -> Result<Option<LifeCategory>> {
    let Some(key) = context(entry, transfer) else {
        return Ok(None);
    };
    let recent = chrono::Utc::now().timestamp_millis() - 90 * day;
    let id: Option<String> = db
        .query_row(
            "SELECT categoryId FROM lifePreferences
         WHERE domain=?1 AND subject=?2 AND scene=?3 AND direction=?4
           AND (tier='fixed' OR (?5 AND tier='stable' AND lastUsed>=?6))
           AND NOT EXISTS (SELECT 1 FROM lifeCloudPaused p
               WHERE p.kind='preference' AND p.localKey=lifePreferences.id)
         ORDER BY tier='fixed' DESC LIMIT 1",
            params![
                key.domain,
                key.subject,
                key.scene,
                key.direction,
                !transfer,
                recent
            ],
            |row| row.get(0),
        )
        .optional()
        .map_err(error)?;
    let Some(id) = id else {
        return Ok(None);
    };
    Ok(resolve(db, &id)?.filter(|c| c.kind == key.direction && c.hidden != Some(true)))
}

// 固定规则与自动偏好分别占一条，修改账单或撤销不会覆盖固定规则。
fn store(db: &Connection, preference: &LifePreference, now: i64) -> Result<String> {
    let subject = subjectKey(&preference.subject);
    let scene = normalize(&preference.scene);
    let domain = preference.domain.as_str();
    let direction = preference.direction.as_deref().unwrap_or_default();
    if !valid(&subject, 100) || !valid(&scene, 100) {
        return Err(TurnError::bad("请填写明确的匹配对象和场景"));
    }
    let fixed = preference.fixed.unwrap_or(true);
    if matches!(domain, "ledger" | "transfer") {
        let id = preference
            .category_id
            .as_deref()
            .ok_or_else(|| TurnError::bad("请选择分类"))?;
        let category = resolve(db, id)?.ok_or_else(|| TurnError::bad("分类不存在"))?;
        if !fixed
            || !specific(&scene)
            || domain == "transfer" && scene == normalize(&subject)
            || category.kind != direction
            || category.hidden == Some(true)
            || preference.value.is_some()
        {
            return Err(TurnError::bad("请核对固定规则的方向和分类"));
        }
    } else if !direction.is_empty()
        || preference.category_id.is_some()
        || preference.value.as_deref().is_none_or(|v| !valid(v, 100))
    {
        return Err(TurnError::bad("请填写有效的生活偏好值"));
    }
    if !fixed && !enabled(db, domain)? {
        return Err(TurnError::bad("已关闭该领域的偏好学习"));
    }
    let tier = if fixed { "fixed" } else { "other" };
    let existing: Option<String> = db
        .query_row(
            "SELECT id FROM lifePreferences
         WHERE domain=?1 AND subject=?2 AND scene=?3 AND direction=?4 AND (tier='fixed')=?5",
            params![domain, subject, scene, direction, fixed],
            |row| row.get(0),
        )
        .optional()
        .map_err(error)?;
    if let Some(id) = &preference.id {
        let oldTier: String = db
            .query_row(
                "SELECT tier FROM lifePreferences WHERE id=?1 AND domain=?2",
                params![id, domain],
                |row| row.get(0),
            )
            .optional()
            .map_err(error)?
            .ok_or_else(|| TurnError::busy("请刷新偏好"))?;
        if oldTier == tier {
            if existing.as_ref().is_some_and(|other| other != id) {
                return Err(TurnError::busy("该场景已有规则，请先核对"));
            }
            db.execute(
                "UPDATE lifePreferences SET subject=?2,scene=?3,direction=?4,categoryId=?5,
                        value=?6,lastUsed=?7 WHERE id=?1",
                params![
                    id,
                    subject,
                    scene,
                    direction,
                    preference.category_id,
                    preference.value,
                    now
                ],
            )
            .map_err(error)?;
            return Ok(id.clone());
        }
        if !fixed || oldTier == "fixed" || existing.is_some() {
            return Err(TurnError::busy("请核对已有的固定规则"));
        }
    }
    if let Some(id) = existing {
        let same: bool = db
            .query_row(
                "SELECT categoryId IS ?2 AND value IS ?3 FROM lifePreferences WHERE id=?1",
                params![id, preference.category_id, preference.value],
                |row| row.get(0),
            )
            .map_err(error)?;
        if !same {
            return Err(TurnError::busy("该场景已设置其他偏好，请按原标识修改"));
        }
        return Ok(id);
    }
    let id = newId();
    db.execute(
        "INSERT INTO lifePreferences(id,domain,subject,scene,direction,categoryId,value,tier,hits,lastUsed)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,0,?9)",
        params![id, domain, subject, scene, direction, preference.category_id, preference.value, tier, now],
    ).map_err(error)?;
    if !fixed {
        trim(db, "other", 256)?;
    }
    Ok(id)
}

fn trim(db: &Connection, tier: &str, limit: i64) -> Result<()> {
    // 按最近使用索引保留最新记录，连续 30 天未使用的临时偏好自然先于近期记录释放。
    db.execute(
        "DELETE FROM lifePreferences WHERE id IN (
            SELECT id FROM lifePreferences WHERE tier=?1 ORDER BY lastUsed DESC,id DESC LIMIT -1 OFFSET ?2
         )",
        params![tier, limit],
    ).map_err(error)?;
    Ok(())
}

fn list(
    db: &Connection,
    command: &LifeCommand,
    domain: &str,
    result: &mut LifeResult,
) -> Result<()> {
    let filter = command.preference.as_ref();
    let subject = filter.map(|p| subjectKey(&p.subject));
    let scene = filter.map(|p| normalize(&p.scene));
    let direction = filter.and_then(|p| p.direction.as_deref());
    let mut statement = db.prepare(
        "SELECT id,domain,subject,scene,nullif(direction,''),categoryId,value,tier='fixed',hits,lastUsed,
                count(*) OVER()
         FROM lifePreferences WHERE domain=?1 AND (hits>0 OR tier IN ('fixed','other'))
           AND (?2 IS NULL OR subject=?2) AND (?3 IS NULL OR scene=?3)
           AND (?4 IS NULL OR direction=?4) AND (?5 IS NULL OR (tier='fixed')=?5)
         ORDER BY tier='fixed' DESC,lastUsed DESC,id LIMIT ?6 OFFSET ?7",
    ).map_err(error)?;
    let mut rows = statement
        .query(params![
            domain,
            subject,
            scene,
            direction,
            filter.and_then(|p| p.fixed),
            command.limit.unwrap_or(50).clamp(1, 100),
            command.offset.unwrap_or(0).max(0),
        ])
        .map_err(error)?;
    while let Some(row) = rows.next().map_err(error)? {
        result.total = row.get(10).map_err(error)?;
        result.preferences.push(LifePreference {
            id: row.get(0).map_err(error)?,
            domain: row.get(1).map_err(error)?,
            subject: row.get(2).map_err(error)?,
            scene: row.get(3).map_err(error)?,
            direction: row.get(4).map_err(error)?,
            category_id: row.get(5).map_err(error)?,
            value: row.get(6).map_err(error)?,
            fixed: row.get(7).map_err(error)?,
            count: row.get(8).map_err(error)?,
            last_used: row.get(9).map_err(error)?,
        });
    }
    Ok(())
}

pub(super) fn handle(
    db: &Connection,
    command: &LifeCommand,
    access: Access,
    result: &mut LifeResult,
) -> Result<()> {
    let preference = command.preference.as_ref();
    let domain = command
        .domain
        .as_deref()
        .or_else(|| preference.map(|p| p.domain.as_str()))
        .unwrap_or("ledger");
    if !matches!(
        domain,
        "ledger" | "transfer" | "reminder" | "shopping" | "belonging"
    ) || preference.is_some_and(|p| p.domain != domain)
    {
        return Err(TurnError::bad("请选择有效的生活偏好领域"));
    }
    if access == Access::Ledger && !matches!(domain, "ledger" | "transfer") {
        return Err(TurnError::forbidden("账本仅能管理记账和转账规则"));
    }
    match command.action.as_str() {
        "preferences" => list(db, command, domain, result)?,
        "savePreference" => {
            let mut saved = preference
                .ok_or_else(|| TurnError::bad("请指定生活偏好"))?
                .clone();
            saved.id = Some(store(db, &saved, chrono::Utc::now().timestamp_millis())?);
            saved.fixed = Some(saved.fixed.unwrap_or(true));
            saved.count = None;
            saved.last_used = None;
            result.preferences.push(saved);
            result.total = 1;
        }
        "previewClearPreferences" | "clearPreferences" | "forgetPreference" => {
            clearPreferences(db, command, domain, result)?;
        }
        "setLearning" => {
            let flag = command
                .enabled
                .ok_or_else(|| TurnError::bad("请指定学习开关"))?;
            db.execute(
                "INSERT INTO lifeLearning(domain,enabled) VALUES(?1,?2)
                 ON CONFLICT(domain) DO UPDATE SET enabled=excluded.enabled",
                params![domain, flag],
            )
            .map_err(error)?;
        }
        _ => return Err(TurnError::bad("未知偏好操作")),
    }
    result.learning_enabled = Some(enabled(db, domain)?);
    Ok(())
}

struct ClearGrant {
    token: String,
    created: Instant,
    digest: [u8; 32],
}

// 预览只读数据库。仅保留本机页面最近一次预览的短时票据，范围变化后必须重新核对。
static clearGrant: parking_lot::Mutex<Option<ClearGrant>> = parking_lot::Mutex::new(None);

fn clearTarget<'a>(db: &Connection, command: &'a LifeCommand) -> Result<Option<&'a str>> {
    if command.domain.is_none()
        || command.origin.is_some()
        || command.peer.is_some()
        || command.query.is_some()
        || command.kind.is_some()
        || command.start.is_some()
        || command.end.is_some()
        || command.limit.is_some()
        || command.offset.is_some()
        || command.category_change.is_some()
        || command.remember.is_some()
        || command.format.is_some()
        || command.upload.is_some()
        || !command.pages.is_empty()
        || command.action == "forgetPreference" && command.preference.is_none()
        || command.action == "clearPreferences" && command.preference.is_some()
    {
        return Err(TurnError::bad("请选择本机的一个生活领域或一条偏好"));
    }
    let Some(pref) = &command.preference else {
        return Ok(None);
    };
    let id = pref
        .id
        .as_deref()
        .ok_or_else(|| TurnError::bad("请选择要遗忘的偏好"))?;
    let matches: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM lifePreferences
             WHERE id=?1 AND domain=?2 AND subject=?3 AND scene=?4 AND direction=?5
               AND categoryId IS ?6 AND value IS ?7 AND (tier='fixed')=?8 AND hits=?9 AND lastUsed=?10)",
            params![
                id,
                pref.domain,
                pref.subject,
                pref.scene,
                pref.direction.as_deref().unwrap_or_default(),
                pref.category_id,
                pref.value,
                pref.fixed,
                pref.count,
                pref.last_used
            ],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !matches || pref.fixed != Some(command.enabled.unwrap_or(false)) {
        return Err(TurnError::busy("偏好已变化，请刷新后核对"));
    }
    Ok(Some(id))
}

// 逐行核对修订，避免数量相同的替换沿用旧预览，也不把整批反馈载入内存。
fn countAndHash(
    db: &Connection,
    sql: &str,
    domain: &str,
    id: Option<&str>,
    digest: &mut Sha256,
) -> Result<(i64, i64)> {
    let mut statement = db.prepare(sql).map_err(error)?;
    let mut rows = statement.query(params![domain, id]).map_err(error)?;
    let mut counts = [0, 0];
    while let Some(row) = rows.next().map_err(error)? {
        let group: bool = row.get(0).map_err(error)?;
        counts[usize::from(group)] += 1;
        digest.update(row.get::<_, String>(1).map_err(error)?);
    }
    Ok((counts[0], counts[1]))
}

fn measureClear(
    db: &Connection,
    stamp: &str,
    domain: &str,
    id: Option<&str>,
    includeFixed: bool,
) -> Result<(LifePreferencePreview, [u8; 32])> {
    let mut digest = Sha256::new();
    digest.update(
        serde_json::to_vec(&(
            db.path(),
            stamp,
            domain,
            id,
            includeFixed,
            enabled(db, domain)?,
        ))
        .map_err(|_| super::super::serviceError())?,
    );
    let (learned, fixed) = countAndHash(
        db,
        "SELECT tier='fixed',json_array(id,subject,scene,direction,categoryId,value,tier,hits,lastUsed)
         FROM lifePreferences WHERE domain=?1 AND (?2 IS NULL OR id=?2) ORDER BY lastUsed DESC,id",
        domain,
        id,
        &mut digest,
    )?;
    let (undoFeedback, feedback) = countAndHash(
        db,
        "SELECT active,json_array(entryId,revision,active,transactionKey,preferenceId,parentId,categoryId,purpose,used,replacedBy)
         FROM lifeFeedback WHERE domain=?1 AND (?2 IS NULL OR preferenceId=?2) ORDER BY active,entryId",
        domain,
        id,
        &mut digest,
    )?;
    let suggestions = if feedback > 0 {
        suggestions::removedSuggestions(db, domain, id)?
    } else {
        0
    };
    digest.update(suggestions.to_le_bytes());
    let counts = LifePreferencePreview {
        token: String::new(),
        learned,
        fixed,
        feedback,
        undo_feedback: undoFeedback,
        suggestions,
    };
    Ok((counts, digest.finalize().into()))
}

fn clearPreferences(
    db: &Connection,
    command: &LifeCommand,
    domain: &str,
    result: &mut LifeResult,
) -> Result<()> {
    let includeFixed = command.enabled.unwrap_or(false);
    let expired = || TurnError::busy("清理范围已变化或预览已失效，请重新预览");
    let grant = if command.action == "previewClearPreferences" {
        None
    } else {
        let token = command.text.as_deref().ok_or_else(expired)?;
        if command.confirmed != Some(true) {
            return Err(TurnError::bad("请先核对并确认清理范围"));
        }
        let grant = clearGrant
            .lock()
            .take_if(|grant| grant.token == token)
            .ok_or_else(expired)?;
        Some(grant)
    };
    let id = clearTarget(db, command)?;
    let (mut counts, digest) = measureClear(db, &result.stamp, domain, id, includeFixed)?;
    result.total = counts.learned + counts.feedback + counts.undo_feedback;
    if includeFixed {
        result.total += counts.fixed;
    }
    let Some(grant) = grant else {
        counts.token = newId();
        *clearGrant.lock() = Some(ClearGrant {
            token: counts.token.clone(),
            created: Instant::now(),
            digest,
        });
        result.preference_preview = Some(counts);
        return Ok(());
    };
    if result.total == 0
        || grant.digest != digest
        || grant.created.elapsed() >= Duration::from_secs(300)
    {
        return Err(expired());
    }
    // 连同可撤销的旧贡献一起清除，撤销账单只会恢复仍存在的贡献。
    db.execute(
        "DELETE FROM lifeFeedback WHERE domain=?1 AND (?2 IS NULL OR preferenceId=?2)",
        params![domain, id],
    )
    .map_err(error)?;
    db.execute(
        "DELETE FROM lifePreferences WHERE domain=?1 AND (?2 IS NULL OR id=?2) AND (?3 OR tier<>'fixed')",
        params![domain, id, includeFixed],
    )
    .map_err(error)?;
    crate::life::cloud::pausePreferences(db)
}

fn learnedId(db: &Connection, key: &Context, now: i64) -> Result<String> {
    db.query_row(
        "INSERT INTO lifePreferences(id,domain,subject,scene,direction,tier,hits,lastUsed)
         VALUES(?1,?2,?3,?4,?5,'temporary',0,?6)
         ON CONFLICT DO UPDATE SET lastUsed=excluded.lastUsed RETURNING id",
        params![
            newId(),
            key.domain,
            key.subject,
            key.scene,
            key.direction,
            now
        ],
        |row| row.get(0),
    )
    .map_err(error)
}

// 按当前有效贡献重算受影响的单个场景。三票且领先、最后一次反馈一致，才可自动套用。
fn recount(db: &Connection, id: &str, now: i64) -> Result<()> {
    let winner: Option<(String, i64, i64, bool)> = db
        .query_row(
            "WITH totals AS (
                SELECT categoryId,count(*) AS hits,max(used) AS latest
                FROM lifeFeedback WHERE preferenceId=?1 AND active=1 GROUP BY categoryId
             )
             SELECT categoryId,hits,latest,
                    hits*2>sum(hits) OVER() AND categoryId=(
                        SELECT categoryId FROM lifeFeedback WHERE preferenceId=?1 AND active=1
                        ORDER BY used DESC,rowid DESC LIMIT 1
                    )
             FROM totals ORDER BY hits DESC,latest DESC,categoryId LIMIT 1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
        .map_err(error)?;
    if let Some((category, count, last, consistent)) = winner {
        let tier = if count >= 3 && consistent && last >= now - 90 * day {
            "stable"
        } else {
            "temporary"
        };
        db.execute(
            "UPDATE lifePreferences SET categoryId=?2,hits=?3,lastUsed=?4,tier=?5
             WHERE id=?1 AND tier IN ('temporary','stable')",
            params![id, category, count, last, tier],
        )
        .map_err(error)?;
    } else {
        // 唯一贡献被删除后，只有主账可撤销的旧版仍需保留匹配键。
        db.execute(
            "UPDATE lifePreferences SET categoryId=NULL,hits=0,tier='temporary',lastUsed=0
             WHERE id=?1 AND tier IN ('temporary','stable')",
            [id],
        )
        .map_err(error)?;
        db.execute(
            "DELETE FROM lifePreferences WHERE id=?1 AND tier='temporary'
             AND NOT EXISTS(SELECT 1 FROM lifeFeedback WHERE preferenceId=?1)",
            [id],
        )
        .map_err(error)?;
    }
    Ok(())
}

pub(in crate::life) fn transactionDigest(
    entry: &LifeEntry,
) -> Option<sha2::digest::Output<Sha256>> {
    let transaction = entry.transaction_id.as_deref()?;
    Some(channelDigest(entry.channel.as_deref(), transaction))
}

pub(in crate::life) fn channelKey(channel: Option<&str>, transaction: &str) -> String {
    format!("transaction:{:x}", channelDigest(channel, transaction))
}

fn channelDigest(channel: Option<&str>, transaction: &str) -> sha2::digest::Output<Sha256> {
    let channel = channel.map(normalize).unwrap_or_default();
    let platform = channels(&channel).first().copied().unwrap_or(&channel);
    transactionHash(platform, transaction)
}

fn transactionHash(channel: &str, transaction: &str) -> sha2::digest::Output<Sha256> {
    let mut digest = Sha256::new();
    digest.update(channel.as_bytes());
    digest.update([0]);
    digest.update(transaction.trim().as_bytes());
    digest.finalize()
}

pub(in crate::life) fn transactionKey(entry: &LifeEntry) -> Option<String> {
    transactionDigest(entry).map(|digest| format!("transaction:{digest:x}"))
}

fn channels(channel: &str) -> &'static [&'static str] {
    match channel {
        "微信" | "微信支付" | "wechat" | "wechatpay" | "weixin" => {
            &["微信", "微信支付", "wechat", "wechatpay", "weixin"]
        }
        "支付宝" | "alipay" => &["支付宝", "alipay"],
        _ => &[],
    }
}

// 旧库用当时的渠道原名计算摘要，按索引补查各旧键，保留原账和反馈。
pub(in crate::life) fn transactionKeys(channel: Option<&str>, transaction: &str) -> Vec<String> {
    let channel = channel.map(normalize).unwrap_or_default();
    let aliases = channels(&channel);
    let key = |name: &str| format!("transaction:{:x}", transactionHash(name, transaction));
    if aliases.is_empty() {
        return vec![key(&channel)];
    }
    aliases.iter().map(|alias| key(alias)).collect()
}

fn contribute(
    db: &Connection,
    entry: &LifeEntry,
    id: &str,
    mode: Feedback,
    now: i64,
) -> Result<()> {
    let transfer = isTransfer(entry);
    let key = context(entry, transfer);
    let category = match &entry.category_id {
        Some(categoryId) => resolve(db, categoryId)?,
        None => None,
    };
    let eligible = matches!(entry.kind.as_str(), "expense" | "income")
        && entry.pending != Some(true)
        && entry.conflict != Some(true);
    let Some(category) = category.filter(|c| eligible && c.kind == entry.kind) else {
        if mode == Feedback::Remember {
            return Err(TurnError::bad("请先确认收支方向、用途与分类"));
        }
        return Ok(());
    };
    if mode == Feedback::Remember {
        let key = key
            .as_ref()
            .ok_or_else(|| TurnError::bad("记住规则需要明确对象、方向和用途"))?;
        store(
            db,
            &LifePreference {
                id: None,
                domain: key.domain.into(),
                subject: key.subject.clone(),
                scene: key.scene.clone(),
                direction: Some(key.direction.clone()),
                category_id: Some(category.id.clone()),
                value: None,
                fixed: Some(true),
                count: None,
                last_used: None,
            },
            now,
        )?;
    }
    let domain = if transfer { "transfer" } else { "ledger" };
    if !enabled(db, domain)? {
        return Ok(());
    }
    let Some(scene) = purpose(entry) else {
        return Ok(());
    };
    let transaction = transactionKey(entry).unwrap_or_else(|| format!("entry:{id}"));
    let duplicate: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM lifeFeedback WHERE active=1 AND transactionKey=?1)",
            [&transaction],
            |row| row.get(0),
        )
        .map_err(error)?;
    if duplicate {
        return Ok(());
    }
    // 外部转账只从明确固定的规则匹配，确认历史只参与用途建议。
    let preferenceId = match key {
        Some(key) if !transfer => Some(learnedId(db, &key, now)?),
        _ => None,
    };
    let parent = category.parent_id.as_ref().unwrap_or(&category.id);
    db.execute(
        "INSERT INTO lifeFeedback(entryId,revision,active,domain,transactionKey,parentId,categoryId,purpose,preferenceId,used)
         VALUES(?1,?2,1,?3,?4,?5,?6,?7,?8,?9)",
        params![id, entry.revision, domain, transaction, parent, category.id, scene, preferenceId, now],
    ).map_err(error)?;
    Ok(())
}

fn retain(old: &LifeEntry, entry: &LifeEntry) -> bool {
    entry.pending != Some(true)
        && entry.conflict != Some(true)
        && entry.category_id.is_some()
        && old.kind == entry.kind
        && old.transaction_id == entry.transaction_id
        && old.channel == entry.channel
        && old.merchant == entry.merchant
        && old.counterparty == entry.counterparty
        && old.direction.as_deref().map(super::flowKind)
            == entry.direction.as_deref().map(super::flowKind)
        && isTransfer(old) == isTransfer(entry)
        && purpose(old) == purpose(entry)
        && (old.category_id == entry.category_id
            || old.subcategory.is_none()
                && entry.subcategory.is_some()
                && old.category == entry.category)
}

// 在主账通过修订检查后调用。前一版只供该条目的对应修订撤销，删除以空替代修订表示。
pub(in crate::life) fn feedback(
    db: &Connection,
    before: Option<&LifeEntry>,
    after: Option<&LifeEntry>,
    mode: Feedback,
) -> Result<()> {
    let Some(item) = after.or(before) else {
        return Ok(());
    };
    if !before
        .into_iter()
        .chain(after)
        .any(|row| matches!(row.kind.as_str(), "income" | "expense" | "transfer"))
    {
        return Ok(());
    }
    let id = item
        .id
        .as_deref()
        .ok_or_else(|| TurnError::bad("账单缺少标识"))?;
    let revision = |row: Option<&LifeEntry>| -> Result<String> {
        match row {
            Some(row) if row.id.as_deref() == Some(id) => row
                .revision
                .clone()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| TurnError::bad("账单缺少修订")),
            Some(_) => Err(TurnError::bad("账单标识不匹配")),
            None => Ok(String::new()),
        }
    };
    let previous = revision(before)?;
    let current = revision(after)?;
    let active = || -> Result<Option<(String, Option<String>)>> {
        db.query_row(
            "SELECT revision,preferenceId FROM lifeFeedback WHERE entryId=?1 AND active=1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(error)
    };
    let old = active()?;
    if let Some((version, _)) = &old {
        if version == &current {
            return Ok(());
        }
        if version != &previous {
            return Err(TurnError::busy("账单反馈版本已变化"));
        }
    }
    let now = chrono::Utc::now().timestamp_millis();
    if mode == Feedback::Undo {
        db.execute(
            "DELETE FROM lifeFeedback WHERE entryId=?1 AND active=1",
            [id],
        )
        .map_err(error)?;
        if after.is_some() {
            db.execute(
                "UPDATE lifeFeedback SET active=1,revision=?2,replacedBy=NULL
                 WHERE entryId=?1 AND active=0 AND replacedBy=?3 AND domain IS NOT NULL",
                params![id, current, previous],
            )
            .map_err(error)?;
        }
    } else {
        if old.is_none() && mode == Feedback::Update {
            return Ok(());
        }
        db.execute(
            "DELETE FROM lifeFeedback WHERE entryId=?1 AND active=0",
            [id],
        )
        .map_err(error)?;
        db.execute(
            "UPDATE lifeFeedback SET active=0,replacedBy=?2 WHERE entryId=?1 AND active=1",
            params![id, current],
        )
        .map_err(error)?;
        if let Some(entry) = after {
            if mode != Feedback::Update {
                contribute(db, entry, id, mode, now)?;
            }
            if old.is_some() && active()?.is_none() && before.is_some_and(|old| retain(old, entry))
            {
                db.execute(
                    "INSERT INTO lifeFeedback(entryId,revision,active,domain,transactionKey,parentId,categoryId,purpose,preferenceId,used)
                     SELECT entryId,?2,1,domain,transactionKey,parentId,?3,purpose,preferenceId,used
                     FROM lifeFeedback WHERE entryId=?1 AND active=0",
                    params![id, current, entry.category_id],
                ).map_err(error)?;
            }
        }
    }
    let prior = old.and_then(|(_, id)| id);
    let next = active()?.and_then(|(_, id)| id);
    if let Some(id) = prior.as_deref().filter(|id| Some(*id) != next.as_deref()) {
        recount(db, id, now)?;
    }
    if let Some(id) = &next {
        recount(db, id, now)?;
    }
    if prior.is_some() || next.is_some() {
        db.execute(
            "UPDATE lifePreferences SET tier='temporary' WHERE id IN (
                SELECT id FROM lifePreferences WHERE tier='stable' AND lastUsed<?1 ORDER BY lastUsed LIMIT 8
             )",
            [now - 90 * day],
        ).map_err(error)?;
        trim(db, "temporary", 256)?;
        trim(db, "stable", 512)?;
    }
    Ok(())
}
