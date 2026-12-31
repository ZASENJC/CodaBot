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
use std::sync::LazyLock;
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

// 口语里常说的用途和商户，排在前面的分类先匹配。词义偏宽，单凭它们不认定一条记录是账单，也不作自动入账依据，
// 只在通用用途和本人的二级分类都认不出时归类。单字的词只供口述记账判断说没说用途，商户名另供其提取。
const everyday: [(&str, &str, &str); 14] = [
    (
        "expense.health",
        "看病 急诊 药 感冒 疫苗 打针 输液 看牙 拔牙 补牙 洗牙 牙医 眼镜 保健品 维生素 口罩 按摩 推拿 瑜伽 游泳 私教 球馆 \
         创可贴 羽毛球 医生 中医 住院 手术 产检 检查 买药 拿药",
        "同仁堂 大参林 益丰 爱尔眼科 乐刻 超级猩猩",
    ),
    (
        "expense.transport",
        "车费 路费 油费 油钱 汽油 火车 动车 飞机 船票 轮渡 坐车 大巴 客车 的士 打的 顺风车 拼车 代驾 租车 单车 骑车 \
         充电桩 洗车 修车 机油 箱油 车险 违章 高速费 公交卡 地铁卡 车位 年检 托运",
        "滴滴 高德打车 T3出行 曹操出行 花小猪 哈啰 青桔 一嗨 神州租车 12306 中石化 中石油 特来电",
    ),
    (
        "expense.home",
        "话费 手机充值 手机费 电话费 网费 流量 煤气 暖气 取暖费 房贷 中介费 搬家 保洁 钟点工 保姆 月嫂 维修 修手机 修电脑 修水管 开锁 换锁 冰箱 \
         洗衣机 净水器 空调 电视 灯泡 台灯 床单 四件套 被子 枕头 窗帘 沙发 桌子 椅子 快递 邮费 运费 宠物 猫粮 狗粮 猫砂 理发 剪头 剪发 \
         美发 烫头 染发 做头发 美甲 美容 洗澡 洗浴 干洗 洗衣",
        "自如 链家 贝壳找房 菜鸟驿站 顺丰 中通 圆通 韵达 宜家",
    ),
    (
        "expense.work",
        "打印 复印 买书 图书 书店 书籍 课本 报班 补习 辅导 兴趣班 班费 考试 报名费 网课 差旅 出差 域名 服务器 幼儿园",
        "新东方 学而思",
    ),
    (
        "expense.subscription",
        "会员 VIP 月费 年费 包月 包年 网盘 云空间",
        "iCloud AppleMusic ChatGPT Claude Netflix Spotify YouTube 爱奇艺 优酷 腾讯视频 芒果TV 网易云音乐 QQ音乐 百度网盘 B站",
    ),
    (
        "expense.shopping",
        "手机 耳机 充电器 充电宝 数据线 键盘 鼠标 电脑 平板 相机 手表 包包 背包 书包 买包 鞋 裤 裙 袜 帽 外套 T恤 衬衫 卫衣 \
         毛衣 大衣 内衣 羽绒服 买鞋 球鞋 皮鞋 裤子 裙子 袜子 帽子 围巾 手套 化妆品 口红 面膜 护肤 香水 防晒 洗面奶 玩具 礼物 鲜花 买花 毛巾 牙刷 沐浴 卫生纸 抽纸 \
         卫生巾 尿不湿 奶粉 垃圾袋 雨伞 杯子 首饰 项链 戒指 耳环 衣 便利店 商场 买东西 逛街 电池 买烟 香烟",
        "淘宝 天猫 京东 拼多多 抖音 小红书 唯品会 得物 闲鱼 1688 优衣库 ZARA 无印良品 名创优品 屈臣氏 丝芙兰 迪卡侬 沃尔玛 \
         永辉 大润发 山姆 Costco 开市客 物美 胖东来 华润万家 家乐福 罗森 美宜佳 便利蜂 全家 全家便利店 7-11 AppleStore 小米之家",
    ),
    (
        "expense.entertainment",
        "KTV 唱歌 唱K 酒吧 剧本杀 密室 桌游 网吧 电竞 滑雪 温泉 动物园 游乐园 游乐场 海洋馆 展览 看展 话剧 音乐节 相声 麻将 打牌 \
         彩票 酒店 宾馆 民宿 住宿 订房 旅行 签证 露营 钓鱼 爬山 划船 台球 点券 玩",
        "迪士尼 环球影城 欢乐谷 万达影城 猫眼 淘票票 Steam 携程 去哪儿 飞猪 同程 如家 汉庭 全季 亚朵",
    ),
    (
        "expense.food",
        "夜宵 宵夜 早点 早茶 茶 小吃 炸鸡 汉堡 披萨 寿司 面条 拉面 拌面 炒面 米线 米粉 螺蛳粉 麻辣烫 麻辣香锅 冒菜 冰淇淋 \
         雪糕 饺子 馄饨 包子 馒头 煎饼 粥 吃面 豆浆 油条 蛋糕 甜品 可乐 酒 矿泉水 买水 拿铁 美式 豆腐 大米 买米 买油 酱油 醋 调料 请客 聚会 \
         下馆子 食堂 排骨 牛肉 猪肉 羊肉 烤肉 买肉 黄焖鸡 海鲜 买鱼 青菜 菜钱 菜市场 喝酒 喝茶 茶叶 下午茶 烤 串 苹果 香蕉 葡萄 草莓 榴莲 橙 橘 桃 梨 瓜 肉 鸡 鸭 鱼 虾 蟹 蛋 葱 菜 吃 喝",
        "星巴克 瑞幸 库迪 Manner 麦当劳 肯德基 KFC 汉堡王 必胜客 达美乐 塔斯汀 华莱士 海底捞 呷哺 喜茶 奈雪 蜜雪冰城 古茗 \
         茶百道 霸王茶姬 沪上阿姨 CoCo 沙县小吃 兰州拉面 萨莉亚 西贝 太二 老乡鸡 全聚德 东来顺 小龙坎 九毛九 鼎泰丰 哈根达斯 永和大王 永和豆浆 真功夫 吉野家 \
         食其家 味千 南城香 和府捞面 点都德 周黑鸭 绝味 良品铺子 三只松鼠 来伊份 好利来 美团 饿了么 盒马 叮咚买菜 \
         小象超市 朴朴 钱大妈 百果园",
    ),
    (
        "expense.other",
        "份子 随礼 礼金 红包 压岁 捐款 罚款 手续费 小费 利息",
        "",
    ),
    (
        "income.salary",
        "提成 绩效 补贴 津贴 补助 加班费 餐补 退休金 养老金 奖学金 公积金",
        "",
    ),
    (
        "income.business",
        "卖 摆摊 稿费 外快 私活 佣金 尾款 定金 设计费 咨询费",
        "",
    ),
    ("income.investment", "利息 理财 基金 股票 房租 租金", ""),
    ("income.gift", "礼 份子 生活费 零花钱", ""),
    ("income.other", "中奖 彩票 返现 返利 退税", ""),
];

// 分类、是否商户、原文和比对用的写法。预先规范化，免得每个分句重复处理。
static everydayWords: LazyLock<Vec<(&str, bool, &str, String)>> = LazyLock::new(|| {
    let mut output = Vec::new();
    for (id, uses, names) in everyday {
        for (shop, list) in [(false, uses), (true, names)] {
            let words = list.split_whitespace();
            output.extend(words.map(|word| (id, shop, word, normalize(word))));
        }
    }
    output
});

/// 话里提没提到这家店。也是日常用语的店名，要说「在、去、到、从」才算，「北京东路」里的不是京东。
fn mentions(text: &str, name: &str) -> bool {
    let mut common = "得物 物美 全家 如家 全季 一嗨 自如 太二 真功夫".split(' ');
    let common = common.any(|word| word == name);
    let named = |(at, _): (usize, &str)| {
        let before = &text[..at];
        if common {
            before.ends_with(['在', '去', '到', '从'])
        } else {
            !before.ends_with(['南', '北'])
        }
    };
    text == name || text.match_indices(name).any(named)
}

fn everydayMatch(kind: &str, text: &str, single: bool) -> Option<&'static str> {
    let text = normalize(text);
    let mut rows = everydayWords.iter().filter(|row| direction(row.0) == kind);
    let found = rows.find(|(_, shop, word, key)| {
        if *shop {
            mentions(&text, key)
        } else {
            text == *key || text.contains(key) && (single || word.chars().count() > 1)
        }
    });
    found.map(|row| row.0)
}

/// 归类时单字的词要正好就是整个用途：「鱼」是餐饮，「鱼缸」不是。
pub(super) fn casual(kind: &str, text: &str) -> Option<&'static str> {
    everydayMatch(kind, text, false)
}

/// 话里有没有说到用途，单字也算。
pub(super) fn homely(kind: &str, text: &str) -> Option<&'static str> {
    everydayMatch(kind, text, true)
}

/// 句子里提到的常见商户，取名字最长的一个。
pub(super) fn brand(text: &str) -> Option<&'static str> {
    let text = normalize(text);
    everydayWords
        .iter()
        .filter(|(_, shop, _, key)| *shop && mentions(&text, key))
        .max_by_key(|row| row.3.len())
        .map(|row| row.2)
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
    } else if let Some(category) = inferred.or_else(|| {
        let mut clues = entry.purpose.iter().chain(entry.merchant.iter());
        clues.find_map(|text| casual(kind, text)).and_then(root)
    }) {
        setCategory(entry, category);
    } else {
        entry.category = Some("待分类".into());
    }
    Ok(entry.image_digest.is_some()
        && entry.category_id.is_some()
        && entry.purpose.as_deref().is_some_and(|purpose| clearPurpose(kind, purpose)))
}
