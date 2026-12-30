//! 账本分类、用途和本机生活偏好。所有写入复用主账持有的事务。
pub(super) mod preference;
pub(super) mod suggestions;

use super::{
    Access, LifeCommand, LifeEntry, LifeResult, Result, TurnError,
    database::{decode, error},
    newId,
};
use coda_contracts::LifeCategory;
use rusqlite::{Connection, OptionalExtension, params};
use unicode_normalization::UnicodeNormalization;

pub(super) use preference::{Feedback, channelKey, feedback, transactionKey, transactionKeys};

/// 同一渠道与流水号在两端独立录入时，沿用同一主账标识和现有修订冲突协议。
pub(super) fn entryId(item: &LifeEntry) -> String {
    use sha2::{Digest, Sha256};
    let digest = preference::transactionDigest(item).or_else(|| {
        item.image_digest
            .as_ref()
            .map(|image| Sha256::digest(format!("receipt:{image}")))
    });
    let Some(digest) = digest else {
        return newId();
    };
    let mut bytes = [0; 16];
    bytes.copy_from_slice(&digest[..16]);
    uuid::Uuid::from_bytes(bytes).to_string()
}

pub(super) fn expenseLabel(name: &str) -> &str {
    primaryId("expense", name)
        .and_then(|key| roots.iter().find(|(id, _)| *id == key))
        .map_or(name, |(_, label)| *label)
}

const day: i64 = 86_400_000;
const roots: [(&str, &str); 14] = [
    ("expense.food", "餐饮"),
    ("expense.transport", "交通"),
    ("expense.shopping", "购物"),
    ("expense.home", "居家"),
    ("expense.health", "健康"),
    ("expense.entertainment", "娱乐"),
    ("expense.work", "工作"),
    ("expense.subscription", "订阅"),
    ("expense.other", "其他"),
    ("income.salary", "薪资"),
    ("income.business", "经营"),
    ("income.investment", "投资"),
    ("income.gift", "礼金"),
    ("income.other", "其他"),
];

pub(super) fn initialize(db: &Connection) -> Result<()> {
    suggestions::initialize(db)?;
    preference::initialize(db)
}

pub(super) fn clearLocal(db: &Connection) -> Result<()> {
    preference::clearLocal(db)?;
    db.execute_batch(
        "DELETE FROM lifeCategoryNames;
         DELETE FROM lifeCategories;",
    )
    .map_err(error)
}

pub(super) fn reading(action: &str) -> Option<bool> {
    match action {
        "categoryOptions"
        | "categories"
        | "preferences"
        | "previewCategory"
        | "previewClearPreferences" => Some(true),
        "saveCategory" | "mergeCategory" | "ignoreCategory" | "backfillCategory"
        | "savePreference" | "forgetPreference" | "clearPreferences" | "setLearning" => Some(false),
        _ => None,
    }
}

pub(super) fn handle(
    db: &Connection,
    command: &LifeCommand,
    access: Access,
    result: &mut LifeResult,
) -> Result<()> {
    let action = command.action.as_str();
    let read = reading(action).ok_or_else(|| TurnError::bad("未知分类或偏好操作"))?;
    let allowed = match (access, action) {
        (Access::Page, _) => true,
        (
            _,
            "setLearning" | "previewClearPreferences" | "clearPreferences" | "forgetPreference",
        ) => false,
        (Access::Review, _) => read,
        (Access::Ledger, _) => !read,
        _ => false,
    };
    if !allowed {
        return Err(TurnError::forbidden("请通过对应的生活入口管理分类与偏好"));
    }
    if !command.items.is_empty() {
        return Err(TurnError::bad("分类和偏好操作请单独提交"));
    }
    match action {
        "preferences"
        | "savePreference"
        | "setLearning"
        | "previewClearPreferences"
        | "clearPreferences"
        | "forgetPreference" => preference::handle(db, command, access, result),
        _ => suggestions::handle(db, command, result),
    }
}

pub(super) fn normalize(value: &str) -> String {
    value
        .nfkc()
        .flat_map(char::to_lowercase)
        .filter(|c| !c.is_whitespace())
        .collect()
}

pub(super) fn valid(value: &str, limit: usize) -> bool {
    !value.trim().is_empty()
        && value.chars().count() <= limit
        && !value.chars().any(char::is_control)
}

pub(super) fn validate(entry: &LifeEntry) -> Result<()> {
    let fields = [
        &entry.subcategory,
        &entry.category_id,
        &entry.merchant,
        &entry.counterparty,
        &entry.direction,
        &entry.purpose,
        &entry.channel,
    ];
    if fields
        .iter()
        .any(|s| s.as_deref().is_some_and(|v| !valid(v, 100)))
        || entry
            .transaction_id
            .as_deref()
            .is_some_and(|v| !valid(v, 200))
        || !matches!(
            entry.direction.as_deref(),
            None | Some("expense" | "income" | "in" | "out")
        )
    {
        return Err(TurnError::bad("请核对交易方向、分类和交易信息"));
    }
    if !matches!(
        entry.kind.as_str(),
        "expense" | "income" | "refund" | "transfer"
    ) && (fields.iter().any(|s| s.is_some())
        || entry.transaction_id.is_some()
        || entry.pending.is_some())
    {
        return Err(TurnError::bad("仅账单支持填写交易信息"));
    }
    Ok(())
}

// 旧截图使用 in/out。本人互转、钱包匹配和偏好统一使用 income/expense。
fn flowKind(value: &str) -> &str {
    match value {
        "in" => "income",
        "out" => "expense",
        other => other,
    }
}

pub(super) fn normalizeDirection(entry: &mut LifeEntry) {
    if let Some(direction) = &mut entry.direction
        && matches!(direction.as_str(), "in" | "out")
    {
        *direction = flowKind(direction).to_owned();
    }
}

fn direction(id: &str) -> &'static str {
    if id.starts_with("income.") {
        "income"
    } else {
        "expense"
    }
}

pub(super) fn root(id: &str) -> Option<LifeCategory> {
    let (sort, &(id, name)) = roots.iter().enumerate().find(|(_, (key, _))| *key == id)?;
    Some(LifeCategory {
        id: id.into(),
        name: name.into(),
        kind: direction(id).into(),
        parent_id: None,
        hidden: None,
        sort: Some(sort as i64),
    })
}

fn resolve(db: &Connection, id: &str) -> Result<Option<LifeCategory>> {
    if let Some(category) = root(id) {
        return Ok(Some(category));
    }
    db.query_row(
        "SELECT id,parentId,name,hidden,sort FROM lifeCategories WHERE id=?1",
        [id],
        suggestions::fromRow,
    )
    .optional()
    .map_err(error)
}

pub(super) fn primaryId(kind: &str, name: &str) -> Option<&'static str> {
    let kind = if kind == "refund" { "expense" } else { kind };
    let name = match (kind, name.trim()) {
        ("expense", "吃饭" | "餐费" | "食品" | "食材" | "饮食") => "餐饮",
        ("expense", "出行" | "交通出行") => "交通",
        ("expense", "日用" | "日用品" | "日用百货") => "购物",
        ("expense", "住房" | "家居" | "房租" | "水电") => "居家",
        ("expense", "医疗" | "医药" | "健身" | "医疗健康") => "健康",
        ("expense", "休闲" | "休闲娱乐") => "娱乐",
        ("expense", "学习" | "教育" | "办公") => "工作",
        ("expense", "会员订阅") => "订阅",
        ("income", "工资" | "工资薪金" | "奖金" | "薪水") => "薪资",
        ("income", "兼职" | "接单" | "经营收款" | "项目回款" | "兼职结算") => {
            "经营"
        }
        ("income", "理财" | "投资收益") => "投资",
        ("income", "红包" | "礼金收入") => "礼金",
        (_, name) => name,
    };
    roots
        .iter()
        .find(|(id, label)| direction(id) == kind && *label == name)
        .map(|row| row.0)
}

// 迁移只补确定的关联。旧分类原文、预算和无法辨认的名称留在主账。
pub(super) fn migrate(entry: &mut LifeEntry) {
    normalizeDirection(entry);
    if entry.category_id.is_none() && entry.subcategory.is_none() {
        entry.category_id = entry
            .category
            .as_deref()
            .and_then(|name| primaryId(&entry.kind, name))
            .map(str::to_owned);
    }
}

fn has(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| text.contains(word))
}

// 只识别通用用途。商品描述与商户名分开匹配，防止综合平台覆盖商品。
fn industries(kind: &str) -> &'static [(&'static str, &'static [&'static str])] {
    match kind {
        "income" => &[
            (
                "经营",
                &[
                    "兼职",
                    "接单",
                    "经营",
                    "项目款",
                    "项目回款",
                    "项目结算",
                    "货款",
                    "销售款",
                    "劳务费",
                    "营业款",
                ],
            ),
            ("薪资", &["薪资", "工资", "薪水", "奖金", "年终奖", "发薪"]),
            ("投资", &["投资收益", "分红", "股息", "利息", "理财收益"]),
            ("礼金", &["礼金", "红包", "压岁钱", "份子钱"]),
        ],
        "expense" | "refund" => &[
            (
                "订阅",
                &[
                    "订阅",
                    "续费",
                    "自动续订",
                    "连续包月",
                    "连续包年",
                    "会员月费",
                ],
            ),
            (
                "工作",
                &[
                    "发薪",
                    "工资",
                    "薪资",
                    "兼职结算",
                    "兼职人员结算",
                    "劳务费",
                    "办公",
                    "学习",
                    "培训",
                    "教材",
                    "课程",
                    "学费",
                    "文具",
                ],
            ),
            (
                "健康",
                &[
                    "医院", "门诊", "挂号", "医疗", "医药", "药店", "药房", "药费", "健身", "体检",
                    "牙科", "药品", "药物",
                ],
            ),
            (
                "交通",
                &[
                    "打车",
                    "地铁",
                    "加油",
                    "公交",
                    "高铁",
                    "停车费",
                    "停车",
                    "车票",
                    "机票",
                    "出租车",
                    "网约车",
                    "过路费",
                    "通行费",
                    "骑行",
                ],
            ),
            (
                "居家",
                &[
                    "房租", "租金", "水费", "电费", "水电", "燃气", "物业", "家政", "宽带", "家具",
                ],
            ),
            (
                "娱乐",
                &[
                    "娱乐",
                    "电影",
                    "演出",
                    "游戏",
                    "门票",
                    "旅游",
                    "演唱会",
                    "景区",
                ],
            ),
            (
                "餐饮",
                &[
                    "饭", "餐", "咖啡", "奶茶", "外卖", "火锅", "食材", "买菜", "蔬菜", "水果",
                    "鲜肉", "生鲜", "面包", "牛奶", "鸡蛋", "零食", "食品", "饮料", "烧烤", "面馆",
                ],
            ),
            (
                "购物",
                &[
                    "购物",
                    "日用",
                    "纸巾",
                    "洗衣液",
                    "洗发水",
                    "牙膏",
                    "网购",
                    "衣服",
                    "服装",
                    "服饰",
                    "鞋子",
                    "超市",
                    "百货",
                ],
            ),
        ],
        _ => &[],
    }
}

pub(super) fn semantic(kind: &str, text: &str) -> Option<&'static str> {
    industries(kind)
        .iter()
        .find(|(_, words)| has(text, words))
        .map(|row| row.0)
}

// 通用行业只凭明确、单一的商品用途自动归类。商户名和宽泛词仍可给出编辑建议。
fn clearPurpose(kind: &str, purpose: &str) -> bool {
    let mut hits = industries(kind).iter().filter(|(_, words)| has(purpose, words));
    let Some((_, words)) = hits.next() else {
        return false;
    };
    hits.next().is_none()
        && words.iter().any(|word| {
            !matches!(*word, "饭" | "餐" | "购物" | "网购" | "百货" | "超市")
                && purpose.contains(word)
        })
}

pub(super) fn billKind(text: &str) -> &'static str {
    // 渠道名称中的「支付」不是资金方向。
    let description = text.replace("支付宝", "").replace("微信支付", "");
    let text = description.as_str();
    if text.contains("退款") {
        "refund"
    } else if has(
        text,
        &[
            "给员工",
            "转给",
            "付给",
            "对方已到账",
            "对方已收款",
            "转出",
            "向他人",
        ],
    ) {
        "expense"
    } else if has(text, &["收到", "转入", "入账", "收了", "挣了", "收入"]) {
        "income"
    } else if has(
        text,
        &[
            "支出",
            "付了",
            "支付",
            "花了",
            "发工资",
            "发放工资",
            "工资发放",
            "发薪给",
        ],
    ) {
        "expense"
    } else if has(
        text,
        &[
            "收款",
            "到账",
            "工资",
            "薪资",
            "奖金",
            "回款",
            "兼职结算",
            "接单",
            "股息",
            "分红",
            "投资收益",
            "理财收益",
        ],
    ) {
        "income"
    } else {
        "expense"
    }
}

pub(super) fn transferText(text: &str) -> bool {
    has(
        text,
        &[
            "转账", "转入", "转出", "转给", "互转", "划转", "汇款", "借款", "还款", "代垫", "报销",
        ],
    )
}

pub(super) fn isTransfer(entry: &LifeEntry) -> bool {
    entry.kind == "transfer"
        || entry.tags.iter().any(|tag| tag == "个人转账")
        || entry.counterparty.is_some()
        || transferText(&entry.title)
        || entry.purpose.as_deref().is_some_and(transferText)
        || entry.body.as_deref().is_some_and(|body| {
            body.lines().any(|line| {
                let label = line.trim_start();
                label.starts_with("转账说明") || label.starts_with("转账备注")
            })
        })
}

fn setCategory(entry: &mut LifeEntry, category: LifeCategory) {
    if let Some(parent) = category.parent_id.as_deref().and_then(root) {
        entry.category = Some(parent.name);
        entry.subcategory = Some(category.name);
    } else {
        entry.category = Some(category.name);
        entry.subcategory = None;
    }
    entry.category_id = Some(category.id);
}

pub(super) fn hasSelection(row: &LifeEntry) -> bool {
    let kind = if row.kind == "transfer" {
        row.direction.as_deref().map(flowKind).unwrap_or("")
    } else {
        &row.kind
    };
    row.category
        .as_deref()
        .is_some_and(|name| primaryId(kind, name).is_some())
        || row.category_id.is_some() && row.category.is_none()
}

// 只改标签、备注等资料时保留本人之前确认的收支性质。
pub(super) fn sameBill(old: &LifeEntry, new: &LifeEntry) -> bool {
    matches!(
        old.kind.as_str(),
        "income" | "expense" | "transfer" | "refund"
    ) && old.pending != Some(true)
        && old.conflict != Some(true)
        && old.kind == new.kind
        && old.title == new.title
        && old.cents == new.cents
        && old.direction == new.direction
        && old.purpose == new.purpose
        && old.account == new.account
        && old.destination == new.destination
        && old.counterparty == new.counterparty
        && old.merchant == new.merchant
        && old.channel == new.channel
        && old.transaction_id == new.transaction_id
        && old.category == new.category
        && old.category_id == new.category_id
        && old.subcategory == new.subcategory
}

fn selected(db: &Connection, entry: &mut LifeEntry, kind: &str) -> Result<bool> {
    let parent = entry
        .category
        .as_deref()
        .and_then(|name| primaryId(kind, name));
    let mut id = entry.category_id.clone();
    if let (Some(parent), Some(name)) = (parent, &entry.subcategory)
        && id.as_deref().is_none_or(|id| id == parent)
    {
        id = suggestions::matchName(db, parent, name, true)?;
        if id.is_none() {
            return Err(TurnError::bad("请先创建所选二级分类"));
        }
    }
    let Some(id) = id.as_deref().or(parent) else {
        if entry.subcategory.is_some() {
            return Err(TurnError::bad("请先选择二级分类所属的一级分类"));
        }
        return Ok(entry.category.is_some());
    };
    let Some(category) = resolve(db, id)? else {
        // 账单先于对应的分类定义到达时，保留稳定标识和原始显示名。
        if parent.is_some() && entry.subcategory.is_some() && uuid::Uuid::parse_str(id).is_ok() {
            return Ok(true);
        }
        return Err(TurnError::bad("请选择有效的分类"));
    };
    if category.kind != kind
        || parent.is_some_and(|p| p != category.parent_id.as_deref().unwrap_or(id))
    {
        return Err(TurnError::bad("分类与收支方向或所属一级分类不符"));
    }
    setCategory(entry, category);
    Ok(true)
}

fn classifyTransfer(db: &Connection, entry: &mut LifeEntry, confirmed: bool) -> Result<()> {
    let internal = matches!(entry.purpose.as_deref(), Some("本人互转" | "内部划转"));
    let legacy = entry.kind == "transfer"
        && entry.counterparty.is_none()
        && entry.direction.is_none()
        && entry.purpose.is_none()
        && entry.transaction_id.is_none()
        && entry.channel.is_none();
    if internal || legacy || entry.destination.is_some() {
        // 保留旧版双账户手工划转。新识别的内部划转由主账核对两侧流水或由本人确认。
        let accounts = entry.account.as_deref().zip(entry.destination.as_deref());
        if !(legacy || confirmed && internal)
            || accounts.is_none_or(|(from, to)| from.trim() == to.trim())
        {
            entry.pending = Some(true);
        } else {
            entry.kind = "transfer".into();
        }
        return Ok(());
    }
    if confirmed && entry.direction.is_none() && matches!(entry.kind.as_str(), "expense" | "income")
    {
        entry.direction = Some(entry.kind.clone());
    }
    let Some(kind) = entry.direction.as_deref().map(flowKind).map(str::to_owned) else {
        entry.pending = Some(true);
        return Ok(());
    };
    if entry.kind != "transfer" && entry.kind != kind {
        entry.pending = Some(true);
        return Ok(());
    }
    let chosen = selected(db, entry, &kind)?;
    let purpose = entry.purpose.as_deref().unwrap_or_default();
    let hint = if confirmed && matches!(purpose.trim(), "其他" | "其他用途") {
        primaryId(&kind, "其他")
    } else {
        semantic(&kind, purpose).and_then(|name| primaryId(&kind, name))
    };
    let conflicting = industries(&kind)
        .iter()
        .filter(|(_, words)| has(purpose, words))
        .nth(1)
        .is_some();
    let ambiguous = conflicting
        || has(purpose, &["借款", "还款", "代垫", "报销", "互转", "划转"])
        || has(&entry.title, &["借款", "还款", "代垫", "报销"])
        || kind == "income"
            && has(
                purpose,
                &["发放工资", "工资发放", "发工资", "给员工", "向员工", "转出"],
            )
        || kind == "expense" && has(purpose, &["收到工资", "经营回款", "项目回款", "转入"]);
    if confirmed {
        if !chosen {
            if let Some(category) = hint.and_then(root) {
                setCategory(entry, category);
            } else {
                entry.category = Some("待分类".into());
            }
        }
    } else {
        let rule = preference::matched(db, entry, true)?;
        let Some(rule) = rule.filter(|rule| {
            let parent = rule.parent_id.as_deref().unwrap_or(&rule.id);
            !ambiguous
                && entry.account.is_some()
                && entry.counterparty.is_some()
                && entry.purpose.is_some()
                && hint.is_none_or(|expected| expected == parent)
                && (!chosen || entry.category_id.as_deref() == Some(rule.id.as_str()))
        }) else {
            entry.pending = Some(true);
            return Ok(());
        };
        setCategory(entry, rule);
    }
    entry.kind = kind;
    Ok(())
}

// 返回本次自动归类是否有可靠依据。用户选择、旧分类和普通推荐本身不构成自动入账依据。
pub(super) fn classify(db: &Connection, entry: &mut LifeEntry, confirmed: bool) -> Result<bool> {
    normalizeDirection(entry);
    validate(entry)?;
    if !matches!(
        entry.kind.as_str(),
        "expense" | "income" | "refund" | "transfer"
    ) {
        return Ok(false);
    }
    if entry.category.as_deref() == Some("待确认") {
        entry.pending = Some(true);
        entry.category = None;
    }
    if !confirmed && entry.category.as_deref() == Some("待分类") {
        entry.category = None;
    }
    if entry.purpose.is_none()
        && let Some(body) = &entry.body
    {
        entry.purpose = body.lines().find_map(|line| {
            let (label, value) = line.split_once([':', '：'])?;
            let product = matches!(
                label.trim(),
                "商品说明" | "商品名称" | "商品详情" | "商品" | "用途" | "转账说明" | "转账备注"
            );
            (product && valid(value, 100)).then(|| value.trim().to_owned())
        });
    }
    if entry.kind != "refund" && isTransfer(entry) {
        classifyTransfer(db, entry, confirmed)?;
        return Ok(!confirmed
            && entry.pending != Some(true)
            && matches!(entry.kind.as_str(), "income" | "expense")
            && entry.category_id.is_some());
    }
    let kind = if entry.kind == "income" {
        "income"
    } else {
        "expense"
    };
    if entry.direction.as_deref().is_some_and(|d| flowKind(d) != kind) && entry.kind != "refund" {
        entry.pending = Some(true);
        return Ok(false);
    }
    if selected(db, entry, kind)? {
        return Ok(false);
    }
    let scene = preference::purpose(entry);
    if let Some(category) = preference::matched(db, entry, false)? {
        setCategory(entry, category);
        return Ok(true);
    }
    let inferred = entry
        .purpose
        .iter()
        .chain([&entry.title])
        .chain(entry.merchant.iter())
        .find_map(|text| semantic(kind, text))
        .and_then(|name| primaryId(kind, name))
        .and_then(root);
    let child = match (&inferred, &scene) {
        (Some(parent), Some(scene)) if parent.parent_id.is_none() => {
            suggestions::matchName(db, &parent.id, scene, false)?
        }
        (None, Some(scene)) => suggestions::uniqueMatch(db, kind, scene)?,
        _ => None,
    };
    if let Some(id) = child
        && let Some(category) = resolve(db, &id)?
    {
        setCategory(entry, category);
    } else if let Some(category) = inferred {
        setCategory(entry, category);
    } else {
        entry.category = Some("待分类".into());
    }
    Ok(entry.image_digest.is_some()
        && entry.category_id.is_some()
        && entry.purpose.as_deref().is_some_and(|purpose| clearPurpose(kind, purpose)))
}
