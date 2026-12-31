//! 口述记账：把一句口语拆成一笔或多笔账单。
//! 先逐字认出金额、时间和账户，剩下的文字就是用途，再把用途和金额配对。
//! 全部是本机规则，不联网。有歧义时宁可少填，由本人在表单里核对。
use super::{LifeEntry, Result, TurnError, calendar, capture, category, database};
use chrono::{
    DateTime, Datelike, Days, Local, Months, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta,
    TimeZone, Timelike,
};
use regex::Regex;
use rusqlite::Connection;
use std::{ops::Range, sync::LazyLock};

/// 原话里金额所在的位置。用私用区字符占位，免得和用户自己写的 # 混淆，规则里仍写作 #。
const spot: char = '\u{e000}';

macro_rules! pattern {
    ($($name:ident = $text:expr;)*) => {
        $(static $name: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(&$text.replace('#', "\u{e000}")).expect(stringify!($name))
        });)*
    };
}

// ---- 断句 ----

pattern! {
    // 「1、早餐八块 2、打车二十三」的编号。
    listed = r"^\s*[0-9]{1,2}(?:[、)）]|\.[^0-9])";
}

/// 按标点断句。千分位逗号、小数点和编号不断开。
fn clauses(text: &str) -> Vec<&str> {
    let mut output = Vec::new();
    let mut start = 0;
    for (at, c) in text.char_indices() {
        let after = &text[at + c.len_utf8()..];
        let stop = match c {
            ',' => {
                let before = text[..at].bytes().rev().take_while(u8::is_ascii_digit);
                !(1..=3).contains(&before.count())
                    || after.bytes().take_while(u8::is_ascii_digit).count() != 3
            }
            '.' => {
                !after.starts_with(|c: char| c.is_ascii_alphanumeric())
                    && !listed.is_match(&text[start..])
            }
            _ => "，。；;！!？?…\n\r".contains(c) || c == ' ' && listed.is_match(after),
        };
        if stop {
            output.push(text[start..at].trim());
            start = at + c.len_utf8();
        }
    }
    output.push(text[start..].trim());
    output.retain(|clause| !clause.is_empty());
    output
}

/// 全角转半角，去掉识别结果里的零散空格，只留英文单词和数字之间的。
fn squeeze(text: &str) -> String {
    let latin = |c: char| c.is_ascii_alphanumeric();
    let mut output = String::with_capacity(text.len());
    let mut gap = false;
    let mut chars = text.trim().chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() || c.is_control() || c == spot {
            gap = true;
            continue;
        }
        let c = match c {
            '￥' => '¥',
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
            // 听写常把「到账」写成「到帐」。
            '帐' if output.ends_with(['到', '入', '进', '转', '记', '付', '结']) => '账',
            _ => c,
        };
        if std::mem::take(&mut gap) && latin(c) && output.ends_with(latin) {
            output.push(' ');
        }
        // 断句时排除了其他逗号，数字之间剩下的是千分位。
        let grouping = c == ',' && output.ends_with(|c: char| c.is_ascii_digit());
        if !(grouping && chars.peek().is_some_and(char::is_ascii_digit)) {
            output.push(c);
        }
    }
    output
}

// ---- 数字 ----

/// 金额先按万分之一元累计，「两万五」「三块五毛八」都不经过浮点。
const yuan: i64 = 10_000;
/// 一笔账的上限，单位是分，与主账校验一致。
const most: i64 = 999_999_999_999;

/// 每组首字是量词，后面是接上就成了别的词的字：「三十五包子」说的不是三十五包。
const counters: &str = "个性体 位置子 名片创牌 人民情工寿均 口香红罩味水 杯子垫 瓶子装盖 碗筷 份子儿 件 条子 斤 克 \
    升级舱 米饭粉线酒糕其 张 台灯球费历币 部门队 本子来月周地人身 只花要有付用收是 支付出教架 枝 根本据 双人十肩眼层 \
    套餐票装圈房 盒饭马子 包子邮车月年裹包装夜间厢 袋子装 箱子包 桶装 罐头 听歌课书音演说 串串门 片子 颗 粒 盘子点 \
    锅巴盔贴包底 顿 次日 趟 场地馆 站台 层板 楼下上 号码 路费上边口由灯 年费卡货会夜终糕底初 月饼卡费票嫂底初子 \
    日用常料本历式元币圆 天然猫气天津 周边末围黑大生六一二三四五日 秒杀 分期给开享摊红别店钱一二两三四五六七八九十几0123456789 岁 折扣叠 度假 寸 季卡票 \
    排骨队练 座位套椅机 桌游子布椅面 节日目 页 章 集合 辆 架 头发盔疼像绳饰 间 栋 家里乐政具电用人教长属居庭常门 \
    单车独买位人词反肩 笔记芯筒袋 把手 束 朵 棵 盆栽友 副食本业 对吧了象联不 组装队 批发改 种子植草 类 项目链圈 \
    道具路歉 遍 晚饭餐上点会霜宴安 夜宵市里班跑店场晚 倍 成人都本品 封面窗 星巴期 级 期末货间 代驾购付买金打 款 幅 \
    首饰付先都 轮胎椅渡 壶 勺 顶 桩 户 步行骤 圈 吨 亩 堂食 段 剂 卷 匹克";
/// 说用途时可以省去的量词：「买了一件外套」。
macro_rules! units {
    () => {
        "个件杯碗瓶罐份条张本只支双套副盒包袋箱桶串顿次趟场部台把束对间桌根颗片盘锅斤家辆朵盆棵幅"
    };
}

pattern! {
    arabic = r"^[0-9]+(?:\.[0-9]+)?";
    decimals = r"^(?:[0-9]{1,2}|[零一二三四五六七八九]{1,2})";
    measures = r"^(?:公斤|千克|毫升|公里|千米|厘米|毫米|平方|平米|英寸|个?小时|个?钟头?|分钟|刻钟|积分|金币|点券|里地|毫安时?|[%℃]|(?i:km|kg|ml|cm|mm|gb|mb|mah|g|m)(?:[^a-zA-Z]|$))";
    // 带数字或时间字样的词，整个跳过。
    fixed = r"^(?:买[一二两三四五]送[一二两三]|第二[杯件份个]半价|三明治|三文鱼|三里屯|三亚|三星|三只松鼠|三得利|[三四]件套|四川|四季|五花肉|五粮液|五谷|五金|五道口|五角场|五香[粉牛豆蛋]|六神|六福|七喜|七匹狼|七鲜|八宝[粥饭菜]|八喜|八达岭|九价|九寨沟|九阳|十[足字]|百(?:[事货岁丽度]|香果|果园)|千[层岛味图]|万[达科能圣]|一点[点儿]|一些|一次性|一卡通|一嗨|一加手机|一体|一鸣|一[起共直般样定半边路会整]|一早上|一块儿?[儿吃去玩喝看逛聚]|二手|二维码|两面针|双十[一二]|双1[12]|4[Ss]店?|7-(?:11|[Ee]leven)|85度|58同城|12306|100(?:86|10)|999(?:感冒|皮炎|胃|足金|纯金)|361(?:度|运动|跑|鞋)|(?:9[258]|0)号?[汽柴]油|[一两十]元店|20[0-9]{2}(?:日历|台历|挂历|新?款|版)|[248][Kk](?:电视|显示|投影|超清|高清|蓝光|屏)|下午茶|(?:中午|晚上|早上)饭|午夜场|明日方舟|今日头条|周[六五]福|疯狂星期四|有一点|差一点)";
}

struct Number {
    value: i64,
    len: usize,
    /// 只有一个汉字，如「三」，单独出现时多半不是金额。
    single: bool,
}

fn digit(c: char) -> Option<i64> {
    let mut chinese = "零一二三四五六七八九".chars();
    match c {
        '〇' => Some(0),
        '两' => Some(2),
        '0'..='9' => c.to_digit(10).map(i64::from),
        _ => chinese.position(|d| d == c).map(|n| n as i64),
    }
}

fn scale(c: char) -> Option<i64> {
    Some(match c {
        '十' => 10,
        '百' => 100,
        '千' | 'k' | 'K' => 1_000,
        '万' | 'w' | 'W' => 10_000,
        '亿' => 100_000_000,
        _ => return None,
    })
}

/// 开头的量词，如「杯」「公里」。
fn counter(text: &str) -> Option<&str> {
    if let Some(unit) = measures.find(text) {
        // 字母单位的匹配多带了后面一个字：「16G399」的单位是 G。
        let latin = text.bytes().take_while(u8::is_ascii_alphabetic).count();
        return Some(if latin > 0 {
            &text[..latin]
        } else {
            unit.as_str()
        });
    }
    let text = text.strip_prefix(['多', '来', '几']).unwrap_or(text);
    let mut chars = text.chars();
    let (unit, next) = (chars.next()?, chars.next());
    // 「三两白酒」的两是重量，「三两个人」「三两百」的是数字。
    if unit == '两' {
        let (unit, rest) = text.split_at(unit.len_utf8());
        let digit = counter(rest).is_some() || rest.starts_with(['百', '千', '万', '大', '小']);
        return (!digit).then_some(unit);
    }
    let group = counters
        .split_whitespace()
        .find(|group| group.starts_with(unit))?;
    let others = &group[unit.len_utf8()..];
    next.is_none_or(|c| !others.contains(c))
        .then(|| &text[..unit.len_utf8()])
}

/// 没收进词表的量词：数字后面只跟着一个字，或「大」「小」加一个字，如「三屉」「两大提」。
fn measured(text: &str) -> Option<&str> {
    let closed = |c| "的了吧呢啊呀哦嘛哈呗用微支刷现".contains(c) || !char::is_alphabetic(c);
    let word = text.split(|c| digit(c).is_some() || closed(c)).next()?;
    let size = word.trim_start_matches(['大', '小']).chars().count();
    // 「充一百送二十」的送、「米五十油八十」的油、「烫了三百」「贵了」的烫和贵都不是量词。
    let other = "和跟加又再送返减抵找给付花收退共到去整钱多来也都全贵值亏好真太挺很不\
        米油盐菜肉鱼虾蟹蛋糖茶酒饭果梨桃枣葱蒜姜汤粥药书笔花烟票鞋"
        .contains(word)
        || text[word.len()..].starts_with('了');
    (!other && size < 2 && weight(word) == 0).then_some(word)
}

/// 读出开头的数字，阿拉伯数字和汉字可以混写：1.5万、3千5、一百二、两千三、三十五点五。
fn number(text: &str) -> Option<Number> {
    let (mut total, mut section, mut unit) = (0_i64, 0_i64, 1_i64);
    // 还没配上单位的数、它的位置，以及是不是一位整数。
    let (mut held, mut heldAt, mut brief) = (None, 0, false);
    let (mut zero, mut len) = (false, 0);
    while let Some(c) = text[len..].chars().next() {
        let rest = &text[len..];
        let after = &rest[c.len_utf8()..];
        let next = after.chars().next();
        let mut step = c.len_utf8();
        let word = len > 0 && fixed.is_match(rest) && !rest.starts_with("一块");
        if word || measures.is_match(rest) {
            break; // 二十|三明治，三十一|一共，五|千克
        }
        if let Some(run) = arabic.find(rest).filter(|_| held.is_none()) {
            let (whole, part) = run.as_str().split_once('.').unwrap_or((run.as_str(), ""));
            // 超过十位的是单号，按零处理。
            let whole = Some(whole).filter(|whole| whole.len() < 11).unwrap_or("0");
            held = Some(
                whole.parse::<i64>().ok()? * yuan + format!("{part:0<4.4}").parse::<i64>().ok()?,
            );
            (heldAt, brief, step) = (len, run.len() == 1, run.len());
        } else if let Some(n) = digit(c).filter(|_| !c.is_ascii()) {
            match held {
                // 「一百零五」「零点五」里的零。「零食」「找零九十」的不是。
                None if n == 0 => match next {
                    Some('点') if len == 0 => held = Some(0),
                    Some(c) if len > 0 && digit(c).is_some() => zero = true,
                    _ => break,
                },
                None => (held, heldAt, brief) = (Some(n * yuan), len, true),
                // 「十五六」「两三百」取前一个数。
                Some(last)
                    if brief
                        && n > 1
                        && last == (n - 1) * yuan
                        && next.is_none_or(|c| "十百千万块元毛多来".contains(c)) => {}
                Some(_) => break,
            }
        } else if let Some(run) = decimals.find(after).filter(|_| c == '点' && len > 0) {
            let mut size = yuan;
            for n in run.as_str().chars().filter_map(digit) {
                size /= 10;
                held = Some(held.unwrap_or(0) + n * size);
            }
            (heldAt, brief, step) = (len, false, step + run.len());
        } else if let Some(size) = scale(c) {
            let latin =
                c.is_ascii() && (held.is_none() || next.is_some_and(|c| c.is_ascii_alphabetic()));
            // 「35百货」「三百五百」不是一个数。
            let clash =
                held.is_some_and(|n| n >= 10 * yuan) || (2..10_000).contains(&unit) && size >= unit;
            if latin || clash && size < 10_000 {
                break;
            }
            let part = match held.take() {
                None if c == '十' && (len == 0 || zero || unit > 10) => yuan,
                None if len == 0 && matches!(next, Some('来' | '把')) => yuan, // 百来块、千把块
                None if size < 10_000 || section + total == 0 => break,
                part => part.unwrap_or(0),
            };
            if size < 10_000 {
                section += part * size;
            } else {
                // 亿连同前面的万一起乘。大得离谱的不是金额，就此打住，免得溢出。
                let kept = if size == 10_000 { total } else { 0 };
                let grown = (total - kept + section + part).checked_mul(size)?;
                total = grown.checked_add(kept).filter(|n| *n <= most * 100)?;
                section = 0;
            }
            (unit, zero) = (size, false);
        } else {
            break;
        }
        len += step;
    }
    let mut value = total + section;
    if let Some(n) = held {
        if !brief || zero || unit < 100 {
            value += n;
        } else if counter(&text[len..]).is_some() {
            len = heldAt; // 「三百四个人」的四归后面的量词
        } else {
            value += n * unit / 10; // 「一百二」是一百二十
        }
    }
    let single = unit == 1 && brief && !text.starts_with(|c: char| c.is_ascii());
    (len > 0).then_some(Number { value, len, single })
}

/// 整段都是数字时的整数值。
fn small(text: &str) -> Option<i32> {
    let number = number(text).filter(|n| n.len == text.len() && n.value % yuan == 0)?;
    i32::try_from(number.value / yuan).ok()
}

// ---- 时间 ----

/// 时段和餐次：什么时候开始、没说钟点时取几点。按当天零点起的分钟数，过了 1440 是次日。
const slots: [(&str, i32, i32); 13] = [
    ("凌晨", 0, 60),
    ("一大早|大清早|大早上|一早|清早|清晨|早晨|早上", 60, 480),
    ("上午", 60, 600),
    ("中午|正午|晌午", 600, 720),
    ("下午|午后", 720, 900),
    ("傍晚|黄昏", 960, 1080),
    ("大晚上|晚上|晚间|夜晚", 1020, 1170),
    ("大半夜|半夜|深夜|午夜|夜里", 1320, 1470),
    ("早餐|早饭|早点|早茶|早上饭", 240, 480),
    ("午饭|午餐|中饭|中午饭", 600, 720),
    ("下午茶", 720, 930),
    ("晚饭|晚餐|晚上饭|年夜饭", 960, 1110),
    ("夜宵|宵夜", 1200, 1350),
];
/// slots 里前几项是时段，其余是餐次。
const periods: usize = 8;

macro_rules! numeral {
    () => {
        "[0-9]{1,3}|[一二两三四五六七八九十]{1,3}"
    };
}

pattern! {
    nearDay = r"^(大前|前|昨|今)(天|儿个?|日|早上?|晨|晚上?|夜里?)";
    // 将来的事，钱是现在花的。
    coming = concat!(r"^(?:(?:大后|明|后)(?:天|儿个?|日|早上?|晨|晚上?|夜里?)|下下?个?(?:周|星期|礼拜)[一二三四五六日天末1-6]?|下下?个?月(?:", numeral!(), r")[号日])");
    ago = concat!(r"^(半|", numeral!(), r")个?(半)?(天|日|周|星期|礼拜|月|年|小时|钟头|分钟)(?:之前|以前|前)");
    lately = r"^(?:刚才|刚刚|方才|前(?:几|两|些)天)";
    week = r"^(?:(上上|上|这|本)(?:一?个)?)?(?:周|星期|礼拜)([一二三四五六日天末1-6])?";
    monthDay = concat!(r"^(?:(上上|上|这|本)个?月|(", numeral!(), r")月)?(", numeral!(), r")([号日])?");
    // 「买了 1 月 3 号回家的高铁票」「订了周六的包间」，说的是用的日子，不是花钱的时候。
    booked = r"^的?[^买订抢付花]{0,8}(?:票|酒店|宾馆|民宿)";
    reserved = r"(?:订|定|预约)了?$";
    // 5号线、3号楼、2号门。「5号房租」「5号机票」仍是日期。
    numbered = r"^(?:[线楼店桌厅院窗位球仓馆码油]|[汽柴]油|电池|门(?:$|[^票诊])|房(?:$|[^租贷])|机(?:$|[^票场])|车(?:$|[^票险费贷]))";
    lastMonth = r"^(上上|上)个?月(?:$|[买交花付去打吃看充订缴在和给])";
    clock = concat!(r"^(", numeral!(), r")(?::([0-5][0-9])|点(?:钟|整|(半)|([一三])刻|过?((?:零|0)?(?:", numeral!(), r"))(分)?)?)(?:多|左右)?");
}

/// 一处时间说法。几处拼起来才完整：「昨天」「晚上」「八点半」。
#[derive(Clone, Copy, Default, PartialEq)]
struct When {
    day: Option<NaiveDate>,
    slot: Option<usize>,
    clock: Option<(i32, i32)>,
    /// 半小时前、刚才。提前买票订房的也是刚才。
    back: Option<TimeDelta>,
}

impl When {
    fn on(day: NaiveDate) -> Self {
        Self {
            day: Some(day),
            ..Self::default()
        }
    }

    fn stated(&self) -> bool {
        *self != Self::default()
    }

    fn fill(&mut self, other: &Self) {
        self.day = self.day.or(other.day);
        self.slot = self.slot.or(other.slot);
        self.clock = self.clock.or(other.clock);
        self.back = self.back.or(other.back);
    }

    /// 时间说一次，后面几笔没再说时沿用。只说了餐次或钟点的，沿用日期。
    fn inherit(&mut self, last: &Self) {
        if !self.stated() {
            *self = *last;
        } else if self.back.is_none() {
            self.day = self.day.or(last.day);
        }
    }

    /// 说到的钟点，换成当天零点起的分钟数。
    fn minutes(&self, now: NaiveDateTime) -> Option<i32> {
        let (hour, minute) = self.clock?;
        if !(1..=12).contains(&hour) {
            return Some(hour * 60 + minute);
        }
        let early = hour % 12 * 60 + minute;
        if let Some(slot) = self.slot {
            // 落在时段开始后的十二小时内：下午三点、晚上一点。
            return Some(early + (slots[slot].1 - early + 719).max(0) / 720 * 720);
        }
        // 没说上午下午：今天的取最近一次，往日的一点到六点算下午。
        let late = early + 720;
        let past = now.hour() as i32 * 60 + now.minute() as i32;
        let morning = if self.day.is_none_or(|day| day == now.date()) {
            (360..=past).contains(&early) && late > past
        } else {
            hour > 6
        };
        Some(if morning && hour < 12 { early } else { late })
    }

    /// 账单不会发生在未来。晚于现在时往前推，时段已经开始或明说是今天的用现在。
    fn settle(&self, now: NaiveDateTime) -> NaiveDateTime {
        // 「昨天买了下周五的票」取昨天。
        if let Some(back) = self
            .back
            .filter(|back| !back.is_zero() || self.day.is_none())
        {
            return now - back;
        }
        let mut day = self.day.unwrap_or(now.date());
        let exact = self.minutes(now).map(|at| (at, at));
        let slot = self.slot.map(|slot| (slots[slot].1, slots[slot].2));
        let Some((from, usual)) = exact.or(slot) else {
            return day.and_time(now.time());
        };
        let at = |day: NaiveDate, minutes: i32| {
            day.and_time(NaiveTime::MIN) + TimeDelta::minutes(minutes.into())
        };
        for _ in 0..3 {
            if at(day, usual) <= now {
                return at(day, usual);
            }
            let begun = from < usual && at(day, from) <= now;
            if begun || self.day.is_some() && usual < 1440 {
                break;
            }
            day = day - Days::new(1);
        }
        now
    }
}

/// 从这个月或今年往前找，最近一个不晚于今天的日子。
fn latest(
    today: NaiveDate,
    step: u32,
    pick: impl Fn(NaiveDate) -> Option<NaiveDate>,
) -> Option<NaiveDate> {
    let first = today.with_day(1)?;
    (0..9)
        .filter_map(|n| pick(first.checked_sub_months(Months::new(n * step))?))
        .find(|day| *day <= today)
}

/// 开头的日期。priced 表示紧跟在金额后面。
fn date(head: &str, rest: &str, priced: bool, today: NaiveDate) -> Option<(When, usize)> {
    let days = |n: i32| When::on(today - TimeDelta::days(n.into()));
    let months = |n: i32| today.checked_sub_months(Months::new(n as u32));
    let since = |minutes: i32| When {
        back: Some(TimeDelta::minutes(minutes.into())),
        ..When::default()
    };
    let shift = |word: Option<regex::Match<'_>>| match word.map(|m| m.as_str()) {
        Some("上上") => 2,
        Some("上") => 1,
        _ => 0,
    };
    if let Some(word) = coming.find(rest) {
        return Some((since(0), word.len()));
    }
    if let Some(parts) = nearDay.captures(rest) {
        let mut when = days(match &parts[1] {
            "大前" => 3,
            "前" => 2,
            "昨" => 1,
            _ => 0,
        });
        when.slot = match parts[2].chars().next()? {
            '早' | '晨' => Some(1),
            '晚' => Some(6),
            '夜' => Some(7),
            _ => None,
        };
        return Some((when, parts[0].len()));
    }
    if let Some(parts) = ago.captures(rest) {
        let (count, half) = match (small(&parts[1]), parts.get(2)) {
            (None, _) => (0, 1), // 半小时前
            (Some(n), half) => (n, i32::from(half.is_some())),
        };
        let when = match &parts[3] {
            "分钟" => since(count),
            "小时" | "钟头" => since(count * 60 + half * 30),
            "天" | "日" => days(count),
            "月" => When::on(months(count)? - Days::new(half as u64 * 15)),
            "年" => When::on(months(count * 12 + half * 6)?),
            _ => days(count * 7),
        };
        return Some((when, parts[0].len()));
    }
    if let Some(word) = lately.find(rest) {
        let past = word.as_str().starts_with('前');
        return Some((if past { days(2) } else { since(0) }, word.len()));
    }
    // 「一周一次」不是周一，「二十周二打车」是。
    let counting = !priced && head.ends_with(|c| c == '每' || digit(c).is_some());
    if let Some(parts) = week.captures(rest).filter(|_| !counting) {
        let (weeks, after) = (shift(parts.get(1)), &rest[parts[0].len()..]);
        // 「这周一共」的一不是周一。
        let name = parts.get(2).filter(|m| !fixed.is_match(&rest[m.start()..]));
        let name = name.and_then(|m| m.as_str().chars().next());
        let index = match name {
            None if weeks == 0 => return None,
            None => return Some((days(weeks * 7), parts[0].len())),
            Some('日' | '天') => 6,
            Some('末') => 5,
            Some(name) => digit(name)? as i32 - 1,
        };
        // 本周还没到的取上一周，周日说「周末」就是今天。
        let when = match today.weekday().num_days_from_monday() as i32 + weeks * 7 - index {
            1 if name == Some('末') => days(0),
            back if back < 0 && (reserved.is_match(head) || booked.is_match(after)) => since(0),
            back if back < 0 => days(back + 7),
            back => days(back),
        };
        return Some((when, parts[0].len()));
    }
    if let Some(parts) = monthDay.captures(rest) {
        let day = small(&parts[3])? as u32;
        let after = &rest[parts[0].len()..];
        let month = parts.get(2).and_then(|m| small(m.as_str()));
        // 「12月30」可以省去「号」，「12月30块」「5号线」「5日」不是日期。
        let dated = match parts.get(4).map(|m| m.as_str()) {
            Some("号") => !numbered.is_match(after),
            Some(_) => month.or(parts.get(1).map(|_| 0)).is_some(),
            None => {
                month.is_some()
                    && parts[3].is_ascii()
                    && !after.starts_with(|c| "块元毛个.".contains(c) || digit(c).is_some())
            }
        };
        let found = match month {
            _ if !dated => None,
            Some(month) => latest(today, 12, |first| {
                NaiveDate::from_ymd_opt(first.year(), month as u32, day)
            }),
            None if parts.get(1).is_some() => {
                let first = months(shift(parts.get(1)))?.with_day(1)?;
                first
                    .with_day(day)
                    .or(Some(first + Months::new(1) - Days::new(1)))
            }
            None => latest(today, 1, |first| first.with_day(day)),
        };
        let day = found?.min(today);
        // 「5号机票」多半是哪天买的，「5号的机票」是哪天用的。
        let ticket = booked.find(after);
        let ahead = reserved.is_match(head)
            || ticket.is_some_and(|ticket| month.is_some() || ticket.as_str().contains('的'));
        // 上一个同月同日已过去十个月，说的是两个月内要用的票和房。
        let far = month.is_none() || today - day > TimeDelta::days(305);
        let early = parts.get(1).is_none() && ahead && far;
        return Some((if early { since(0) } else { When::on(day) }, parts[0].len()));
    }
    // 「上个月交了房租」说的是时间，「上个月的房租」说的是哪一期。
    let parts = lastMonth.captures(rest)?;
    let word = parts[0].trim_end_matches(|c| c != '月');
    Some((When::on(months(shift(parts.get(1)))?), word.len()))
}

/// 开头的钟点。joined 表示紧跟在日期或时段后面，lone 表示前面还没说到用途。
fn hour(rest: &str, joined: bool, lone: bool) -> Option<(When, usize)> {
    let parts = clock.captures(rest)?;
    let hour = small(&parts[1]).filter(|hour| *hour <= 24)?;
    let mut len = parts[0].len();
    let mut minute = match (parts.get(2), parts.get(3), parts.get(4)) {
        (Some(m), ..) => m.as_str().parse().ok()?,
        (_, Some(_), _) => 30,
        (.., Some(m)) => small(m.as_str())? * 15,
        _ => 0,
    };
    if let Some(m) = parts.get(5) {
        let after = &rest[m.end()..];
        let named = parts.get(6).is_some();
        if !named && !joined && m.as_str().chars().count() == 1 {
            return None; // 三点五是小数
        }
        // 「十九点八九」「三点零五元」读不成分钟，是小数。
        let spelled = m.as_str().chars().count() == 2 && !m.as_str().contains(['十', '两']);
        let cash = after.starts_with(['块', '元']) || !m.as_str().starts_with('零');
        if !named && spelled && cash && !m.as_str().is_ascii() {
            return None;
        }
        let digits = m.as_str().trim_start_matches(['零', '0']);
        minute = if digits.is_empty() { 0 } else { small(digits)? };
        // 「三点二十块」的二十是钱，「八点两个包子」的两是数量。
        let other = after.starts_with(['块', '元', '毛']) || counter(after).is_some();
        if !named && other || minute > 59 {
            (minute, len) = (0, m.start());
        }
    }
    // 「一点水果」「早餐八点外卖二十」里的点不是钟点。
    let named = parts[0].contains(['半', '刻', '分', '钟', '整', ':']);
    let vague =
        &parts[1] == "一" || !lone && rest[len..].starts_with(['外', '菜', '单', '餐', '了']);
    let when = When {
        clock: Some((hour, minute)),
        ..When::default()
    };
    (joined || named || !vague).then_some((when, len))
}

/// 位置 at 处的时间说法。last 是紧挨着的前一处说法。
fn moment(
    text: &str,
    at: usize,
    last: Option<&Mark>,
    lone: bool,
    today: NaiveDate,
) -> Option<(When, usize)> {
    let (head, rest) = text.split_at(at);
    let numeral = |c: char| c.is_ascii_digit() || c == '.';
    if head.ends_with('第') || head.ends_with(numeral) && rest.starts_with(numeral) {
        return None;
    }
    // 「昨晚上班」「早上网费」的「上」属于后面的词。
    let trim = |len: usize| {
        let split = rest[..len].ends_with('上')
            && rest[len..].starts_with(['班', '课', '网', '车', '楼', '厕']);
        if split { len - '上'.len_utf8() } else { len }
    };
    if let Some((when, len)) = date(head, rest, matches!(last, Some(Mark::Money(_))), today) {
        return Some((when, trim(len)));
    }
    let ticket = |len: usize| {
        let ahead = reserved.is_match(head) || booked.is_match(&rest[len..]);
        ahead.then(TimeDelta::zero)
    };
    let named = |slot: usize| {
        let name = slots[slot]
            .0
            .split('|')
            .find(|name| rest.starts_with(name))?;
        Some((slot, name.len()))
    };
    if let Some((slot, len)) = (0..periods).find_map(named) {
        // 「花了一下午」说的是时长，「二十一下午」的一是数字。
        let whole = head
            .strip_suffix('一')
            .is_some_and(|head| !head.ends_with('十'));
        let when = When {
            slot: Some(slot),
            back: ticket(len),
            ..When::default()
        };
        return (!whole).then(|| (when, trim(len)));
    }
    let (mut when, len) = hour(rest, matches!(last, Some(Mark::When(_))), lone)?;
    when.back = ticket(len);
    Some((when, len))
}

fn meal(words: &str) -> Option<usize> {
    let said = |slot: &usize| slots[*slot].0.split('|').any(|name| words.contains(name));
    (periods..slots.len()).rev().find(said)
}

// ---- 账户 ----

/// 同一账户的不同叫法统一成第一个词，也收听写常见的别字。
const wallets: [&str; 18] = [
    "微信|微信支付|微信钱包|微信零钱|威信",
    "支付宝|支付宝余额|支付保",
    "花呗|蚂蚁花呗|花贝",
    "白条|京东白条",
    "余额宝",
    "零钱通",
    "云闪付",
    "数字人民币|数币",
    "Apple Pay|ApplePay|苹果支付",
    "月付|美团月付|抖音月付",
    "医保|医保卡",
    "公交卡|交通卡",
    "饭卡|校园卡",
    "现金|现钱",
    "信用卡",
    "储蓄卡|借记卡",
    "银行卡",
    "工资卡",
];

pattern! {
    bank = r"^(?:(招商|工商|建设|农业|中国|交通|邮政储蓄|邮政|邮储|浦发|中信|民生|兴业|光大|平安|广发|华夏|北京|上海|江苏|浙江|宁波|南京|杭州|成都|网商|微众)银行|(招行|工行|建行|农行|中行|交行|招商|邮储|浦发|中信|民生|兴业|光大|平安|广发|华夏))的?(信用卡|储蓄卡|借记卡|银行卡|卡)?";
    payBy = r"(?:都|全)?是?(?:使用|用|刷|走|拿|从|通过|以|扫|付|给)(?:的|了)?(?:都|是)*(?:我的?|自己的?)?$";
    paidBy = r"^(?:里面|里|上面|上)?(?:分期)?(?:扫码|扫|直接|自动|免密)?(?:(?:支付|付款|付|刷卡|刷|扣款|扣|结账|结算|买单)(?:的钱|的|了|掉)?|(?:给|出|走|结|转)的|的)?";
    // 还信用卡、充饭卡、存进余额宝，说的是用途。
    asGoods = r"(?:还|充值?|办|开|绑|存|转|提现|往|交|缴)(?:了|掉|清|到|进|入|个|张|一张)*(?:我的?)?$";
    toward = r"(?:转|提现|存|充|汇|打)[^,]{0,14}(?:到|进|入)$";
    debt = r"信用卡|花呗|白条|借呗|月付";
    asOther = r"^(?:年费|(?:分期)?还[款了掉清]|收益|账单|读书|公众号|群|视频号|好友|流水|奖励|贷|券|流|缴|违约|额度|保险|积分|提现|充值|报)";
    accountLike = r"卡|银行|钱包|支付|现金|账户|存折|基金|余额|零钱";
}

fn opens(text: &str, name: &str) -> bool {
    text.get(..name.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(name))
}

/// 认得的账户写法：统一名称、长度，以及单凭这几个字能不能认定是账户。
fn canonical(text: &str) -> Option<(String, usize, bool)> {
    let wallet = wallets
        .iter()
        .flat_map(|row| row.split('|').map(move |name| (row, name)))
        .filter(|(_, name)| opens(text, name))
        .max_by_key(|(_, name)| name.len());
    if let Some((row, name)) = wallet {
        return Some((row.split('|').next()?.to_owned(), name.len(), true));
    }
    let parts = bank.captures(text)?;
    let name = match parts.get(1).or(parts.get(2))?.as_str() {
        "招行" => "招商",
        "工行" => "工商",
        "建行" => "建设",
        "农行" => "农业",
        "中行" => "中国",
        "交行" => "交通",
        "邮政储蓄" | "邮政" => "邮储",
        name => name,
    };
    let card = parts.get(3).map(|m| m.as_str());
    let kind = match card {
        Some("信用卡") => "信用卡",
        Some("储蓄卡" | "借记卡") => "储蓄卡",
        _ => "",
    };
    // 单说「中信」「平安」也可能是书店、保险。
    let certain = parts.get(1).is_some() || card.is_some();
    Some((format!("{name}银行{kind}"), parts[0].len(), certain))
}

/// 位置 at 处的账户，连同「用」「付的」这些字。认出但不是付款账户时名称为空，留在用途里。
fn account(
    text: &str,
    at: usize,
    floor: usize,
    own: &[(String, String)],
) -> Option<(Option<String>, Range<usize>)> {
    let rest = &text[at..];
    let mine = own.iter().filter(|(key, _)| opens(rest, key));
    let (name, len, certain) = match (mine.max_by_key(|(key, _)| key.len()), canonical(rest)) {
        (Some((key, name)), known) if known.as_ref().is_none_or(|row| key.len() >= row.1) => (
            name.clone(),
            key.len(),
            known.is_some() || accountLike.is_match(key),
        ),
        // 账本里已有「微信支付」时，说「微信」也用它。
        (_, Some((title, len, certain))) => {
            let alias = |key: &str| {
                canonical(key).is_some_and(|(name, size, _)| name == title && size == key.len())
            };
            let same = own.iter().find(|(key, _)| alias(key));
            (same.map_or(title, |(_, name)| name.clone()), len, certain)
        }
        _ => return None,
    };
    let (before, after) = (&text[floor..at], &rest[len..]);
    let lead = payBy.find(before);
    let trail = paidBy.find(after).map_or(0, |found| found.len());
    let stored = matches!(&rest[..len], "公交卡" | "交通卡" | "饭卡" | "校园卡");
    let goods = stored && after.starts_with('充')
        || asGoods.is_match(before)
        || toward.is_match(&text[..at])
        || lead.is_none() && asOther.is_match(after)
        || after.starts_with("利息") && debt.is_match(&rest[..len]);
    // 「中信书店」「小金库」单凭名称不能认定，前后要有收付的说法。
    let used = lead.is_some()
        || trail > 0
        || after.is_empty()
        || after.starts_with(['花', '付', '扣', '刷', '收', '转', '到', '出', '买', '交']);
    if goods || !certain && !used {
        return Some((None, at..at + len));
    }
    let start = lead.map_or(at, |found| floor + found.start());
    Some((Some(name), start..at + len + trail))
}

// ---- 金额 ----

/// 同一笔里出现几个金额时取级别最高的，同级取最后说的。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    /// 单价、人均、税前。
    Each,
    /// 只报了个数。
    Plain,
    /// 花了、收到。
    Spent,
    /// 付了、一共、每人。
    Paid,
    /// 实付、折后、我出。
    Final,
}

#[derive(Clone)]
struct Amount {
    cents: i64,
    rank: Rank,
    total: bool,
    /// 带了「块」这类单位，或紧跟收付动词。
    clear: bool,
    /// 「一斤五块」「第一杯十八」的量词。单价和「两斤」对上时相乘。
    unit: Option<String>,
}

impl Amount {
    fn new(rank: Rank, clear: bool) -> Self {
        let (cents, total, unit) = (0, false, None);
        Self {
            cents,
            rank,
            total,
            clear,
            unit,
        }
    }
}

enum Mark {
    Money(Amount),
    /// 找回的零钱。
    Change(i64),
    /// 原价、优惠、外币：不入账，也不进用途。记下数额，好和前后的金额核对。
    Aside(i64),
    When(When),
    Account(String),
    /// 数量和认不准的数字，留在用途里。单位同金额，按万分之一份计。
    Count(i64, String),
}

struct Token {
    mark: Mark,
    /// 从用途里去掉的部分，含「一共」「用」这类字。
    span: Range<usize>,
    /// 其中数字和单位的部分。
    price: Range<usize>,
}

impl Token {
    fn priced(&self) -> bool {
        matches!(self.mark, Mark::Money(_))
    }
}

macro_rules! currencies {
    () => {
        "(?:美[元金刀]|[日韩欧港澳加新泰台马越][元币圆]|新台币|円|英?镑|泰?铢|卢[布比]|法郎|[刀欧](?:$|[了的])|(?i:usd|hkd|jpy|eur|gbp|krw|sgd|thb))"
    };
}
macro_rules! soft {
    ($text:literal) => {
        concat!($text, "(?:大概|大约|差不多|将近|接近|不到|也就|就|才|是|要|了|有|整整|刚好|正好|得|快|呃|嗯|啊|那个|他|她|人家|老板|师傅|:)*$")
    };
}

pattern! {
    currency = r"(?:¥|RMB|rmb|人民币)$";
    foreign = concat!("^(?:多|来|几)?(?:块钱?)?", currencies!());
    abroad = concat!(r"[$€£]\s*[0-9]|[0-9零一二两三四五六七八九十百千万亿多来几]\s*(?:块钱?)?", currencies!());
    around = r"^(?:多|来)?(?:钱|整)?(?:左右|上下|出头|多)?";
    // 元旦、元宵、元月。「三百元月饼」「五十元宵夜」仍是钱。
    festive = r"^元(?:旦|宵(?:$|[^夜])|月(?:$|[^饼租卡费票嫂供]))";
    voucher = r"^的?(?:代金|优惠|满减|消费|抵用)?券|^的优惠";
    // 金额说完了，后面最多接「了」「微信付的」这类话。
    finale = r"^(?:$|[用微刷现的了吧]|支付)";
    landed = r"^已?经?[到入进]账";
    // 三块蛋糕、一块手表，说的是数量。
    lump = r"^(?:蛋糕|肉|肥皂|香皂|豆腐|巧克力|手表|表|布|糖|饼|披萨|鸡排|牛排|排骨|面包|玻璃|电池|硬盘|屏幕|抹布|毛巾|橡皮|瓷砖|地毯|滑板|西瓜|姜)";
    // 前面说全了用途时，「牛奶十块面包八块」的十块是钱。
    portioned = r"(?:^|[买吃喝点要切过和跟、及加有的共]|[^花付用费]了)$";
    label = r"(?:第|尾号|号码|单号|编号|房间|密码|验证码|取件码|卡号|电话|手机号|航班|车次|车牌|No\.?|\x23|(?:^|[^茶])几|数)$";
    // 在 711 买水、给 10086 充值、1+1 套餐，是名称的一部分。
    lettered = r"^[a-zA-Z](?:[^a-zA-Z]|$)";
    series = r"^(?i:i(?:phone|pad|mac|os)|mac(?:book)?|airpods|ps|ns|xbox|[gr]tx|rx|usb|ddr|kn|sk|wifi|mate|pura|nova|reno|find|note|redmi|oppo|vivo|iqoo)$";
    gauge = r"^[0-9.]+(?i:km|kg|ml|cm|mm|[gmt]b|mah|[gmlt])$";
    maker = r"(?:苹果|华为|荣耀|小米|红米|三星|一加|真我|魅族)$";
    gadget = r"^(?:手[机表环]|平板|耳机|电脑|充|贴|膜|壳|换|修|屏|[Pp])";
    // 「3楼302电费」「朝阳小区401」的房号，「京东618买耳机」的活动名。
    housed = r"(?:[0-9一二三四五六七八九十]号?[楼栋幢层]|单元|小区|公寓|大厦|宿舍)$";
    roomed = r"^(?:室|单元|幢|弄|房[押卡])";
    sale = r"^618(?:买|抢|囤|活动|大促|下单)";
    placed = r"(?:(?:^|[^收挣赚领抢中得拿提找买达捡砍讲降])(?:在|去|到|从|给)|[0-9][+*])$";
    refundChange = soft!(r"找(?:零|回|来|给|补|还|了|我|钱)*");
    conclusion = soft!(r"(?:实付|实际(?:支付|付款?|花费?|到手)?|实[收得发]|到手价?|自[费付掏]|税后|最[后终](?:只?花|只?要|付款?|给|成交)?|(?:用了?)?(?:优惠|满减|红包|(?:代金|优惠|消费|抵用)?券|国补|(?:国家|政府|平台)?补贴)(?:之?后|完|下来)价?(?:付了?|花了?|一共)*|打?了?完?[0-9.一二三四五六七八九点半]*折(?:后|完|下来|之后|以后)?价?|减[完后]|[砍讲降还]价?到|抹零(?:之?后(?:[付给收]了?)?|[付给收算]了?)|只[花付要收用卖]|(?:我|自己)(?:[出付掏垫摊]了?(?:一半|其中)?|的?那[份半])|(?:现在?|活动|特|会员|促销|秒杀|拼团|团购|折扣|优惠)价|成交价?)");
    // 「医保报了五百，自费三百六」「国补六百，实付两千四」的前一个不用自己付。
    waived = r"(?:(?:医保|社保)卡?报销?|国补|(?:国家|政府|平台|商家)补贴?)了?$";
    // 「红包减了八块」「便宜了二十」是优惠，「便宜才十二块」是价钱。
    aside = concat!(soft!(r"(?:原价|标价|定价|吊牌价?|市场价|本来|原来|原本|满|余额|剩下?|剩余|结余|限额|预算|额度|少[付收花]|多[付收]|欠|(?:其中|包括|包含|含)[^#]{0,8})"), r"|(?:国补|补贴|红包|(?:代金|优惠|消费|抵用)?券|积分|满减|会员|活动)?(?:立?减免?|优惠|便宜|省|抵扣?|抹零?|抹掉|涨|降)了?(?:大概|差不多)?$");
    altogether = soft!(r"(?:抹零)?(?:一共|总共|共计?|合计|总计|总价|拢共|统共|[加合]起来|加(?:到|在)?一起|折合|全部|总的)(?:花了?|付了?|用了?|收了?|支出|消费|支付了?|花费)?");
    share = soft!(r"(?:每人|每个人|每位|平摊|均摊|分摊|摊下来|[Aa]{2}制?)(?:下来|后|付了?|出了?|花了?|每人|一人|一个人)*");
    each = soft!(r"(?:单价|均价|人均|平均(?:每人)?|一个?人|一位|税前|应发)(?:消费|花了?)?");
    nth = concat!("第[0-9一二两三四五六七八九十]{1,2}([", units!(), "])(?:花了?|是|要|卖)*$");
    settled = soft!(r"(?:付款|支付|付|掏|结账|买单)(?:掉|出去)?");
    spent = soft!(r"(?:花费|花掉|花销|花|用掉|用|消费|支出|开销)");
    hedge = r"(?:大概|大约|差不多|将近|接近|不到|也就|就|才|是|要|得|约)+$";
    naming = soft!(r"(?:票价|起步价|价格|价钱|价位|价)");
    // 这些动词也是用途的一部分，不从用途里去掉。
    flowing = soft!(r"(?:收到|收|交|缴|充值?|退款|退回|退还|退|给|赚|挣|卖|转账|转|扣款|扣|刷|存|取|还|捐|罚款|罚|赔|输|赢|中|领|发|到账|进账|入账|收入|报销|借|贷|随|包|补|返现|返)(?:到|掉|回来|回|出|来|过来)*(?:我|我们)?");
    perUnit = r"^(?:一|每|/)(小时|天|次|月|年|个?人)";
}

/// 金额前面那几个字说明它是总价、实付还是单价，一并给出这几个字的起点。
/// follows 表示前面已经报过金额，eager 同 figure。返回空表示这个数不用付，如原价和优惠。
fn standing(head: &str, follows: bool, eager: bool) -> Option<(Amount, usize)> {
    let found = |pattern: &Regex| pattern.find(head).map(|m| m.start());
    let behind = |start: usize, others: &str| head[..start].ends_with(|c| others.contains(c));
    // 「充一百送二十」的二十不用付。
    if follows && ["送", "再送", "返", "赠"].contains(&head) || !eager && waived.is_match(head)
    {
        return None;
    }
    // 第一杯十八、第二杯九，各是一笔。
    if let Some(parts) = nth.captures(head) {
        let mut amount = Amount::new(Rank::Plain, false);
        amount.unit = Some(parts[1].to_owned());
        return Some((amount, parts.get(0)?.start()));
    }
    for (pattern, rank) in [
        (&conclusion, Some(Rank::Final)),
        (&aside, None),
        (&altogether, Some(Rank::Paid)),
        (&share, Some(Rank::Paid)),
        (&each, Some(Rank::Each)),
    ] {
        let Some(start) = found(pattern) else {
            continue;
        };
        // 「最后三百」「一共三百」没说是钱，单凭这几个字不算明确的收支。
        let clear = head[start..].contains(['付', '花', '收', '价', '出', '掏', '垫']);
        let mut amount = Amount::new(rank?, clear);
        amount.total = altogether.is_match(head);
        // 一人八十、一位八十。
        if !amount.total && head[start..].starts_with('一') {
            amount.unit = Some("人".into());
        }
        return Some((amount, start));
    }
    // 每杯二十、一斤五块。
    let short = head.trim_end_matches(['是', '要', '卖', '才', '就']);
    let mut recent = short.char_indices().rev().take(4);
    if let Some((start, one)) = recent.find(|(_, c)| matches!(c, '一' | '1' | '每')) {
        let name = &short[start + one.len_utf8()..];
        let whole = counter(name).is_some_and(|unit| unit.len() == name.len());
        if whole && !behind(start, "十0123456789") {
            let mut amount = Amount::new(Rank::Each, false);
            amount.unit = Some(name.to_owned());
            return Some((amount, start));
        }
    }
    if let Some(start) = found(&settled).filter(|start| !behind(*start, "首预到垫代应支")) {
        return Some((Amount::new(Rank::Paid, true), start));
    }
    // 买花、信用、费用不是在说花钱。
    let flowers = "买卖送订种养看插鲜窗桂雪烟棉火兰菊梅桃荷茶樱束朵支枝盆浇葱菜豆米";
    let noun = |start: usize| {
        &head[start..] == "花" && (behind(start, flowers) || head[..start].ends_with("买了"))
            || head[start..].starts_with('用') && behind(start, "费信使家食实日")
    };
    if let Some(start) = found(&spent).filter(|start| !noun(*start)) {
        return Some((Amount::new(Rank::Spent, true), start));
    }
    if let Some(start) = found(&naming) {
        return Some((Amount::new(Rank::Plain, false), start));
    }
    // 「理发 35」末尾的「发」不是收付，要连着「了」「到」这类字才算。
    let clear = found(&flowing).is_some_and(|start| head[start..].chars().count() > 1);
    let rank = if clear { Rank::Spent } else { Rank::Plain };
    let start = found(&hedge).unwrap_or(head.len());
    Some((Amount::new(rank, clear), start))
}

/// 后面接着量词、单位的是数量：「八块三个」「三块五十个」。另起一个数的才是零头：「八块五两斤」。
fn ended(text: &str) -> bool {
    // 「二十三块八点了份外卖」的点是动词。
    let hour = text
        .strip_prefix('点')
        .is_some_and(|rest| !rest.starts_with(['了', '外', '菜', '单', '餐', '份', '个', '杯']));
    let onward = |c: char| c == ':' || !c.is_ascii() && scale(c).is_some();
    let unit = counter(text).or_else(|| measured(text));
    text.starts_with(|c| digit(c).is_some()) || !hour && unit.is_none() && !text.starts_with(onward)
}

/// 「块」「毛」后面的零头：三块五、三块五毛八、三块零五分、35块58。unit 是一位零头的份量。
fn leftover(text: &str, unit: i64) -> (i64, usize) {
    let rest = text.strip_prefix('零').unwrap_or(text);
    let unit = if rest.len() < text.len() {
        yuan / 100
    } else {
        unit
    };
    let mut chars = rest.chars();
    // 「三十块两提」的两是数量。
    let Some(n) = chars
        .next()
        .filter(|c| *c != '两' && !fixed.is_match(rest))
        .and_then(digit)
    else {
        return (0, 0);
    };
    let tail = chars.as_str();
    let size = |tail: &str| text.len() - tail.len();
    if let Some(tail) = tail.strip_prefix(['毛', '角']) {
        let (part, len) = leftover(tail, yuan / 100);
        return (n * yuan / 10 + part, size(tail) + len);
    }
    if let Some(tail) = tail
        .strip_prefix('分')
        .filter(|tail| !tail.starts_with('钟'))
    {
        return (n * yuan / 100, size(tail));
    }
    // 「三百块42码的」「十五块一笼」说的是规格和数量，话说完了或另起一项时才是零头。
    let closed = |tail: &str| {
        finale.is_match(tail)
            || tail.starts_with(['、', '和', '跟'])
            || counter(tail).is_none() && begins(tail)
    };
    let mut next = tail.chars();
    let second = next
        .next()
        .filter(|c| c.is_ascii_digit() && rest.starts_with(|c: char| c.is_ascii_digit()));
    let (part, tail, done) = if let Some(m) = second.and_then(digit) {
        let tail = next.as_str();
        (n * yuan / 10 + m * yuan / 100, tail, closed(tail)) // 35块58
    } else if rest.starts_with('一') {
        (n * unit, tail, closed(tail))
    } else {
        (n * unit, tail, ended(tail))
    };
    if done { (part, size(tail)) } else { (0, 0) }
}

/// 数字后面的货币单位和零头。返回金额和单位的长度，没带单位时为空。
fn price(value: i64, text: &str) -> Option<(i64, usize)> {
    let loose = text.trim_start_matches(['多', '来', '几', '余', '把']);
    let skip = text.len() - loose.len();
    let names = ["人民币", "RMB", "rmb", "大洋"];
    if let Some(unit) = names.iter().find(|unit| loose.starts_with(**unit)) {
        return Some((value, skip + unit.len()));
    }
    let mut chars = loose.chars();
    let (unit, next) = (chars.next()?, chars.next());
    let clear = |others: &str| next.is_none_or(|c| !others.contains(c));
    let end = skip + unit.len_utf8();
    let (value, size) = match unit {
        '元' if festive.is_match(loose) => return None,
        '块' | '元' | '圆' => (value, yuan / 10),
        // 听写常把「块」写成「快」。
        '快' if clear("递餐车乐点速手充捷件艇照慢跑要感") => (value, yuan / 10),
        '毛' if clear("巾衣毯豆血线笔坯孩病") => (value / 10, yuan / 100),
        // 「三角饭团」「八角大料」说的不是钱。
        '角' if next.is_none_or(|c| "钱的了".contains(c) || digit(c).is_some()) => {
            (value / 10, yuan / 100)
        }
        '分' if next == Some('钱') => return Some((value / 100, end)),
        _ => return None,
    };
    let (part, len) = leftover(&text[end..], size);
    Some((value + part, end + len))
}

/// 位置 at 处的数字：带单位的、紧跟收付动词的和单独报出的都可能是金额，跟着量词的是数量。
/// eager 表示这一句没有更像样的金额，「KFC35」这类认不准的也当金额。
fn figure(text: &str, at: usize, last: Option<&Token>, eager: bool) -> Option<Token> {
    let (head, rest) = text.split_at(at);
    let number = number(rest)?;
    let digits = at..at + number.len;
    let after = &text[digits.end..];
    let floor = last.map_or(0, |token| token.span.end);
    // 「¥」前面的才是「花了」「一共」这类字。
    let lead = &head[floor..];
    let sign = currency.find(lead);
    let lead = sign.map_or(lead, |m| &lead[..m.start()]);
    let begin = floor + lead.len();
    let token = |mark, span: Range<usize>| {
        Some(Token {
            mark,
            price: begin..span.end,
            span,
        })
    };
    let count = |unit: &str| {
        // 「两斤半」「一斤三两」连零头一起算。
        let mut more = after[unit.len()..].chars();
        let part = match (more.next(), more.next()) {
            (Some('半'), _) => yuan / 2,
            (Some(n), Some('两')) if unit == "斤" => digit(n).unwrap_or(0) * yuan / 10,
            _ => 0,
        };
        let mark = Mark::Count(number.value + part, unit.to_owned());
        token(mark, at..digits.end + unit.len())
    };
    // 「加元气森林」不是加元。
    let unit = foreign
        .find(after)
        .filter(|m| !after[m.end()..].starts_with(['气', '旦', '宵']));
    if unit.is_some() || head.ends_with(['$', '€', '£']) {
        return token(Mark::Aside(0), at..digits.end + unit.map_or(0, |m| m.len()));
    }
    let priced = price(number.value, after).or(sign.map(|_| (number.value, 0)));
    let explicit = priced.is_some();
    if label.is_match(head) || !explicit && festive.is_match(after) {
        return count("");
    }
    let (value, len) = priced.unwrap_or((number.value, 0));
    let mut end = digits.end + len;
    let alone = |unit: &&str| finale.is_match(&after[unit.len()..]);
    let unit = counter(after).or_else(|| measured(after).filter(alone));
    if let Some(unit) = unit.filter(|_| !explicit) {
        return count(unit);
    }
    let portion = after
        .strip_prefix('块')
        .filter(|_| !eager && number.value <= 20 * yuan && portioned.is_match(lead));
    if portion.is_some_and(|goods| lump.is_match(goods)) {
        return count("块");
    }
    // 单号、编号、「12:」「3-5」「3D」不是金额，「iPhone 15」是型号，「KTV300」不是。
    let dialed = rest.bytes().take_while(u8::is_ascii_digit).count() > 7
        || floor < at && head.ends_with(|c| digit(c).is_some_and(|n| n > 0))
        || after.starts_with(['-', '/', ':', '~', '+', '*'])
        || lettered.is_match(after)
        || head.is_empty() && listed.is_match(text);
    let word = head.trim_end();
    let word = &word[word
        .trim_end_matches(|c: char| c.is_ascii_alphanumeric())
        .len()..];
    // 「停车 12 块 SPA268」「MUJI128 打车 20」的字母是店名，单独成一项，后面不再接名词。
    let shop = word.len() > 1
        && word.bytes().all(|c| c.is_ascii_alphabetic())
        && !series.is_match(word)
        && polish(lead.trim_end().strip_suffix(word).unwrap_or(lead)).is_empty()
        && (finale.is_match(after) || after.starts_with('、') || onset.is_match(after));
    let model = rest.starts_with(|c: char| c.is_ascii_digit())
        && (maker.is_match(head) && gadget.is_match(after)
            || word.ends_with(|c: char| c.is_ascii_alphabetic())
                && !shop
                && !gauge.is_match(word)
                && category::casual("expense", word).is_none());
    let part = model || placed.is_match(head) && !after.is_empty();
    if !explicit && (dialed || part && !eager) {
        return count("");
    }
    end += around.find(&text[end..]).map_or(0, |m| m.len());
    let tail = &text[end..];
    if let Some(found) = refundChange.find(lead) {
        return token(Mark::Change(value / 100), floor + found.start()..end);
    }
    let follows = last.is_some_and(|token| matches!(token.mark, Mark::Money(_)));
    let coupon = voucher.find(tail).map_or(0, |m| m.len());
    let Some((mut amount, start)) = standing(lead, follows, eager).filter(|_| coupon == 0) else {
        let start = aside
            .find(lead)
            .or_else(|| waived.find(lead))
            .map_or(if follows { 0 } else { lead.len() }, |m| m.start());
        return token(Mark::Aside(value / 100), floor + start..end + coupon);
    };
    // 只有一个汉字的数，要在句末或紧跟收付动词才算金额。
    if !explicit && number.single {
        let closed = tail.is_empty() || amount.clear && finale.is_match(tail);
        if !closed || value == yuan && !amount.clear {
            return count("");
        }
    }
    // 五块一斤、88一位
    if amount.rank == Rank::Plain && amount.unit.is_none() && !fixed.is_match(tail) {
        let named = perUnit.captures(tail);
        let named = named.map(|parts| (parts[0].len(), parts[1].to_owned()));
        let unit = named.or_else(|| {
            let rest = tail.strip_prefix(['一', '每', '/'])?;
            let unit = counter(rest)?;
            Some((tail.len() - rest.len() + unit.len(), unit.to_owned()))
        });
        if let Some((len, unit)) = unit {
            end += len;
            (amount.rank, amount.unit) = (Rank::Each, Some(unit));
        }
    }
    amount.cents = value / 100;
    amount.clear |= explicit || landed.is_match(tail);
    if value % 100 != 0 || !(1..=most).contains(&amount.cents) {
        return count("");
    }
    if eager {
        amount.rank = Rank::Each;
    }
    token(Mark::Money(amount), floor + start..end)
}

struct Scene {
    now: NaiveDateTime,
    /// 账本里已有的账户名：去掉空格的写法和原来的写法。
    own: Vec<(String, String)>,
    /// 普通备忘只认有明确钱款线索的分句。
    strict: bool,
}

fn lex(text: &str, scene: &Scene, eager: bool) -> Vec<Token> {
    let today = scene.now.date();
    let mut tokens: Vec<Token> = Vec::new();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        // 数量留在用途里，不隔断前后的说法。
        let before = tokens
            .iter()
            .rfind(|token| !matches!(token.mark, Mark::Count(..)));
        let floor = before.map_or(0, |token| token.span.end);
        let last = before.filter(|_| floor == at).map(|token| &token.mark);
        let found = if let Some(word) = fixed.find(rest) {
            at += word.len();
            None
        } else if let Some((when, len)) = moment(text, at, last, floor == at, today) {
            Some(Token {
                mark: Mark::When(when),
                span: at..at + len,
                price: at..at,
            })
        } else if let Some((name, span)) = account(text, at, floor, &scene.own) {
            at = span.end;
            name.map(|name| Token {
                mark: Mark::Account(name),
                price: at..at,
                span,
            })
        } else {
            let token = figure(text, at, before, eager);
            at += if token.is_none() { c.len_utf8() } else { 0 };
            token
        };
        if let Some(token) = found {
            at = token.span.end;
            tokens.push(token);
        }
    }
    tokens
}

/// 去掉金额、时间和账户后剩下的文字，金额处留一个占位符。
/// raw 保留「花了」「收到」这些字，供判断方向。
fn remains(text: &str, tokens: &[Token], range: Range<usize>, raw: bool) -> String {
    let mut output = String::new();
    let mut at = range.start;
    for token in tokens {
        let gap = if raw && token.priced() {
            &token.price
        } else {
            &token.span
        };
        let inside = token.span.start >= range.start && token.span.end <= range.end;
        if !inside || matches!(token.mark, Mark::Count(..)) {
            continue;
        }
        output += &text[at..gap.start];
        output.extend(token.priced().then_some(spot));
        at = gap.end;
    }
    output + &text[at..range.end]
}

/// 没带单位、后面还接着名词的整数，前面说了东西的是价钱：「酸奶12饼干9」。
/// 前面空着或只说了「买了个」的是型号、规格：「买了台4K电视两千九」「门票2大1小280」，改当数量。
fn weed(text: &str, tokens: &mut [Token]) {
    let Some(last) = tokens.iter().rposition(Token::priced) else {
        return;
    };
    let ending = remains(text, tokens, tokens[last].span.end..text.len(), false);
    let ending = polish(&ending);
    let trailing = begins(ending);
    let mut from = 0;
    for index in 0..=last {
        let (token, later) = (&tokens[index], &tokens[index + 1..]);
        let Mark::Money(amount) = &token.mark else {
            continue;
        };
        let next = later
            .iter()
            .find(|token| !matches!(token.mark, Mark::Count(..)));
        let tail = &text[token.span.end..next.map_or(text.len(), |token| token.span.start)];
        let head = remains(text, tokens, from..token.span.start, false);
        let (head, item) = (polish(&head), polish(tail));
        let bare =
            !amount.clear && token.span.start == token.price.start && amount.cents % 100 == 0;
        let firm = if !bare || item.is_empty() || tail.starts_with('的') {
            true
        } else if head.is_empty() || terse(head) || opener.is_match(head) {
            trailing && (index < last || from > 0)
        } else if housed.is_match(head)
            || roomed.is_match(tail)
            || sale.is_match(&text[token.price.start..])
        {
            false
        } else if tail.starts_with(['、', '和', '跟']) {
            true
        } else if amount.cents < 1_000 {
            // 「雪碧4饼干9」都是小数目，「门票2学生80」的 2 是张数。前面已经报过价的接着算。
            let level = from > 0
                || matches!(next.map(|token| &token.mark), Some(Mark::Money(next))
                    if next.cents <= amount.cents.saturating_mul(30));
            let whole = weight(head) > 1 || head.chars().count() > 1;
            whole && measured(tail).is_none() && (level || weight(item) > 0 || begins(item))
        } else {
            // 汉字的「二百六」不会是型号，但「啤酒十二提六十块」的十二是数量。
            let latin = text[token.price.clone()].starts_with(|c: char| c.is_ascii_digit());
            let alike =
                matches!(next.map(|token| &token.mark), Some(Mark::Money(next)) if !next.clear);
            // 「索尼1000XM5耳机」的 1000 后面还是型号。
            let coded = tail.starts_with(|c: char| c.is_ascii_alphabetic())
                && tail.contains(|c: char| c.is_ascii_digit());
            !(latin && coded) && (measured(tail).is_none() || !latin && alike)
        };
        if firm {
            from = token.span.end;
        } else {
            tokens[index].mark = Mark::Count(0, String::new());
        }
    }
}

// ---- 用途 ----

/// 消费动词。单独出现时后面的词是它的宾语：「充了一百块话费」。
macro_rules! acts {
    () => {
        "买吃喝充交缴加点订定租看打办修换寄洗剪做坐住玩叫报补理拍剃团挂停"
    };
}

pattern! {
    opening = r"^(?:[^\w#]+|包邮|打了?[0-9一二三四五六七八九点半]{1,3}折|这个?(?:月|周|星期|礼拜|季度)|本[周月]|今年|双十[一二]|双1[12]|[0-9]{1,2}[、.)]|第?[0-9一二两三四五六七八九十那这]+笔(?:是|账)?|先|最后|自己|随便|嗯+|呃+|啊|哦|噢|诶|欸|哎呀?|唉|那个|就是说?|然后|接着|之后|后来|再加上|加上|还有|另外|此外|以及|并且|而且|对了|好的|我们俩?|咱们?|俺|又|再|也|都|刚|已经|大概|大约|差不多|可能|好像|应该是?|一共|总共|共计|合计|总计|是|了|呢|吧|嘛|呀|啦|于是|所以|因为|结果|不对|(?:刚才?|我)?说错了?|错了|口误|更正(?:一下)?|[Aa]{2}制?完?|(?:帮我|给我|请|麻烦|要)?(?:再|来)?记(?:录)?(?:一下|一笔|个账|账|上|下)(?:支出|收入|账)?|消费了?|支出了?|开销)";
    closing = r"(?:[^\w#]+|了一?[点些]儿?|的|了|吧|吗|啊|呀|呢|嘛|啦|哦|喽|每人|人均|[Aa]{2}制?完?|现在|大概|大约|差不多|一共|总共|共计|合计|总计|加起来|原价|也就|还有|另外|然后|接着|和|跟|与|又|再|包邮|用了?(?:红包|优惠券|券)|居然|竟然|各自?|分别是?|[一每]个?(?:月|年|天|次|期|季度|学期))$";
    // 「买吃的」的「的」、「酒吧」的「吧」不能丢。
    entire = r"(?:买[吃喝用穿]的|点吃的|酒吧|网吧)$";
    // 金额后面的评价不进用途。
    remark = r"^(?:好|真|太|挺|有点|很|不|比|感觉|觉得|贵|便宜|简直|居然|竟然|超|特别|非常|心疼|划算|值)";
    outing = concat!(r"^(?:去|来|出去|跑去|过去)([", acts!(), r"])");
    // 只说了和谁、在哪、做什么，还差宾语。
    dangling = concat!(
        r"^(?:(?:和|跟|与|同|给|帮|替|陪|请|带|为)[^", acts!(), r"]{1,8})?(?:(?:在|去|到|从)[^", acts!(), r"取拿接送]{0,10})?(?:[",
        acts!(), r"还送退领赚收卖转发包罚赔借存取捐随补投]|充值|收到|转出|转账)?了?$"
    );
    // 「买了个」「来一盒」「给」：东西还没说出来。
    opener = concat!(r"(?:^|了|[买来点要拿整订租换送卖])[一两几这那]?[大小]?[", units!(), r"]$|^(?:在|去|到|从|给|和|跟|用|拿)$");
    awaiting = concat!(r"(?:[", acts!(), r"给发转还退借送包抢领付](?:了|过)+(?:我们?)?(?:一?[", units!(), r"])?|[给发打转还退借送](?:来|过来)?(?:我们?)?|^收了?.{1,6}|^转给.{1,6}|^(?:客户|甲方|房东|老板|公司))$");
    // 「房租交了」「工资到账」「理发店收了我」末尾的动词可以省去。
    paying = r"^(.+?)(?:我们?)?(?:(?:(?:收|交|缴|扣|要|罚|发|卖|赚|挣|赢|输|亏|赔|中|刷|存|垫付|付|垫|花)(?:了|掉)+|收到|收款|到账|入账|进账|收|要|扣)(?:我们?)?|给了)$";
    idle = r"^(?:收[到款]?|退[回还]来?|退给?我|给|要|扣|到账|入账|进账|赚|挣|发|花|付|用|刷|退|转|还|中|拿|收入|支出)$";
    recharge = r"^给?(.{1,8}?)充$";
    undone = r"^(.+?)退(?:回来?|还)?$";
    disposed = r"^把(.{1,12}?)([卖退交修洗换])掉?$";
    several = concat!("(^|[", acts!(), "])[0-9两二三四五六七八九十]+([", units!(), "])");
    // 收到、买到、回去里的字不是在说地点。
    venue = r"(?:^|[^收买找拿领抢送寄转遇看提存赚达等得直现正实过出回])((?:在|去|到|从)(?:[^#]{1,4}的)?)$";
    aboard = r"^(?:里面|里|上面|上|那边|那里|那儿|店里|(?i:app)|小程序|直播间|官网|旗舰店)";
    ride = r"[打坐开骑停]车|地铁|公交|高铁|火车|飞机";
}

fn act(c: char) -> bool {
    acts!().contains(c)
}

/// 去掉开头的 word，后面接着 keep 里的字时不动。
fn shed<'a>(text: &'a str, word: &str, keep: &str) -> &'a str {
    let rest = text.strip_prefix(word);
    rest.filter(|rest| !rest.starts_with(|c| keep.contains(c)))
        .unwrap_or(text)
}

/// 去掉两头的语气词、连词和「我」。
fn polish(text: &str) -> &str {
    let mut text = text;
    loop {
        let before = text;
        text = opening
            .find(text)
            .map_or(text, |found| &text[found.end()..]);
        // 「的士」「我妈」要留着。
        text = shed(text, "的", "士");
        text = shed(text, "我", "们妈爸家老弟妹哥姐儿女爷奶外婆孩男闺媳丈公");
        if let Some(rest) = text.strip_prefix(['就', '还', '要'])
            && (rest.is_empty() || rest.starts_with(|c| "买吃喝打点交去是".contains(c)))
        {
            text = rest;
        }
        if !entire.is_match(text) {
            text = closing
                .find(text)
                .map_or(text, |found| &text[..found.start()]);
        }
        // 「买瓶水都要五块」的「都」不要，「去成都」的要留着。
        if let Some(rest) = text
            .strip_suffix('都')
            .filter(|rest| !rest.ends_with(['成', '首', '故']))
        {
            text = rest;
        }
        if text == before {
            return text;
        }
    }
}

/// 「买了一杯咖啡」记作「买咖啡」，「去吃了个火锅」记作「吃火锅」。两份以上的数量保留。
fn tidy(text: &str) -> String {
    let text = outing.replace(text, "$1");
    let mut output = String::new();
    let mut rest = &*text;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        let last = output.chars().next_back();
        let acting = last.is_some_and(act);
        let aspect =
            c == '了' && last.is_some_and(|c| !"为除罢得饿".contains(c)) && !after.is_empty();
        let one = c == '一'
            && (acting || output.is_empty())
            && !after.starts_with('人')
            && !fixed.is_match(rest);
        // 动词后面的「了」「一」连同量词一起去掉，「打包」不拆。
        if aspect || one || acting && (last != Some('打') || c == '个') {
            // 「抢到了（十号）的门票」去掉时间后多出一个「的」。
            let after = after.strip_prefix('的').filter(|_| aspect).unwrap_or(after);
            let bare = match (aspect, one) {
                (true, _) => after.strip_prefix('一').unwrap_or(after),
                (_, true) => after,
                _ => rest,
            };
            let few = || {
                let left = bare.strip_prefix(['点', '些', '下']).filter(|_| aspect)?;
                let left = Some(left).filter(|left| !left.starts_with(['个', '周', '月', '单']))?;
                Some(left.strip_prefix('儿').unwrap_or(left))
            };
            let goods = counter(bare)
                .filter(|unit| units!().contains(unit))
                .map(|unit| &bare[unit.len()..])
                .or_else(few)
                .or_else(|| bare.strip_prefix('块').filter(|left| lump.is_match(left)))
                .filter(|left| {
                    !left.is_empty() && !left.starts_with(['人', '和', '跟', '半', '多'])
                });
            if let Some(left) = goods.or(aspect.then_some(after)) {
                rest = left;
                continue;
            }
        }
        // 「吃的麦当劳」记作「吃麦当劳」，「打的」和「买吃的和喝的」不动。
        let which = c == '的'
            && last.is_some_and(|c| "吃喝买点坐住看订叫充交缴".contains(c))
            && !(after.is_empty() || after.starts_with(['和', '跟', '、']));
        if !which && !":()\"".contains(c) {
            output.push(c);
        }
        rest = after;
    }
    output
}

/// 提到的常见商户，以及余下的文字：「在星巴克买咖啡」的用途只留「买咖啡」。
fn shop(words: &str) -> (Option<&'static str>, String) {
    let whole = || words.to_owned();
    let Some(name) = category::brand(words) else {
        return (None, whole());
    };
    let Some((before, after)) = words.split_once(name) else {
        return (Some(name), whole());
    };
    let Some(place) = venue.captures(before).and_then(|parts| parts.get(1)) else {
        return (Some(name), whole());
    };
    // 「打车去迪士尼」不是在那里花的钱。
    if !place.as_str().starts_with('在') && ride.is_match(words) {
        return (None, whole());
    }
    let after = aboard.replace(after, "");
    (Some(name), format!("{}{after}", &before[..place.start()]))
}

/// 只说了数量，没说买的是什么：两杯、买了三斤、三个人。
fn vague(words: &str) -> bool {
    let words = words.strip_prefix(act).unwrap_or(words);
    number(words).is_some_and(|number| {
        let rest = words[number.len..].trim_end_matches('人');
        rest.is_empty() || counter(rest).is_some_and(|unit| unit.len() == rest.len())
    })
}

/// 「两件衣服，一件三百一件两百」逐件记账时，每笔只说一件。
fn once(words: &str, unit: &str) -> String {
    tidy(&several.replace_all(words, |parts: &regex::Captures<'_>| {
        if &parts[2] == unit {
            format!("{}一{unit}", &parts[1])
        } else {
            parts[0].to_owned()
        }
    }))
}

/// 只有一个动词，如「卖」。
fn terse(words: &str) -> bool {
    words.chars().count() == 1 && dangling.is_match(words)
}

/// 金额前后的文字合成用途。前面已经说全时，后面的多半是评价，不再接上。
fn phrase(before: &str, after: &str) -> String {
    let before = before.trim_end_matches(['呃', '嗯']);
    let open = |head: &str| head.is_empty() || dangling.is_match(head) || vague(head);
    let mut head = Some(polish(before))
        .filter(|head| !idle.is_match(head) || dangling.is_match(head))
        .unwrap_or_default();
    let rest = Some(polish(after))
        .filter(|rest| !remark.is_match(rest))
        .unwrap_or_default();
    let mut joined = !rest.is_empty() && awaiting.is_match(before);
    // 「吃火锅吃了三百」「午饭吃了二十八」末尾的「吃」可以省去。「租客交房租」的租不是动词。
    let spare = |(at, c): &(usize, char)| {
        let rest = &head[..*at];
        let again = rest.contains(*c) && *c != '租' && (act(*c) || before.ends_with('了'));
        again || act(*c) && at / 3 < 4 && meal(rest).is_some()
    };
    if let Some((at, _)) = head.char_indices().next_back().filter(spare) {
        (head, joined) = (&head[..at], false);
    } else if !open(head)
        && !joined
        && !head.starts_with('把')
        && !relatives.is_match(before)
        && let Some(parts) = paying.captures(before)
    {
        let short = parts.get(1).map_or(head, |m| polish(m.as_str()));
        head = if open(short) { head } else { short };
    }
    // 打车二十三块去机场。
    joined |= rest.starts_with(['去', '到', '回']) && head.contains(['车', '票', '铁', '机']);
    let words = if open(head) || joined {
        // 「充了一百，充的话费」只留一个「充」。
        let twice = head.ends_with(|c| act(c) && rest.starts_with(c));
        let rest = rest.trim_start_matches(|c| twice && act(c));
        tidy(&format!("{head}{rest}"))
    } else {
        tidy(head)
    };
    match polish(&words) {
        "买" => "买东西".into(),
        "吃" => "吃饭".into(),
        "卖" => "卖东西".into(),
        "垫" => "垫付".into(),
        words if idle.is_match(words) => String::new(),
        words if dangling.is_match(words) => words.strip_prefix('在').unwrap_or(words).into(),
        words => {
            let words = recharge.replace(words, "$1充值");
            disposed.replace(&words, "$2$1").into_owned()
        }
    }
}

// ---- 收支方向 ----

pattern! {
    gotBack = soft!(r"(?:退款|退回|退还|退|返还)(?:到账|回来|给我|我)?");
    handedOver = soft!(r"(?:(?:^|[^买卖送种养鲜])花|付|支付|付款|支出|消费|用|交|缴|充|充值|扣|扣款|罚|罚款|赔|捐|随|输|亏|买|(?:收|要|坑|宰|骗|讹)(?:走|取)?了?我(?:们)?)(?:掉|出去|走)?");
    toMe = r"(?:给|还|转|发|打|借|付|分|赔|汇)(?:给|了|过|回)*我(?:们)?(?:了|来)?(?:#|钱|零花|生活费|压岁|红包|工资|奖金)|(?:给|替)我(?:们)?(?:转|发|打|汇|还|退|包)(?:了|过来|来|个|的)|(?:转|打|汇)过来|(?:转|还)给?我(?:了|的)?(?:$|,)|(?:还|转)(?:给|了)*我[^#]{0,6}钱|[跟向找问][^我#]{1,6}借(?:了|#)";
    returned = r"退(?:款|了|回|还|给|货|钱|费|票|押金|差价|订|掉|的)|押金退";
    refunded = r"给[^我买#]{1,5}退|退给[^我#]";
    // 给别人发工资、包红包是支出。
    payroll = r"给了?[^我发了的过#][^我#]{0,6}(?:发|开|结|付|买|包|转|#?的?(?:工资|奖金|红包|压岁钱|生活费|零花钱))|(?:付|支付|发放|结算?)(?:了)?[^我#]{0,4}(?:工资|薪水|奖金)|(?:员工|阿姨|保姆|护工|工人|司机)的?工资|(?:发|包|塞|送)(?:了|出去?)?(?:一?个)?(?:大|小|微信)?红包|扣(?:了|我)*(?:工资|奖金|个税|社保|公积金)|(?:贷|借|用卡|呗|白条|月付|还)[^#]{0,4}利息|随(?:了)?(?:礼|份子)";
    incoming = r"收到|收入|进账|入账|到账|(?:挣|赚)(?:了|到|钱|#)|中奖|中了|赢了|捡了|捡到|返现|返利|领(?:了|到|工资|钱|补贴|红包|奖)|抢(?:到|了)?(?:一?个)?#?的?红包|收(?:了|的)?(?:一?个)?(?:红包|房租|租|礼|份子|学费|货款|定金|尾款|押金|利息|账|钱|#)|收了[^我#个件台辆把张双套本条][^我#]{0,5}#|收款|工资|薪水|薪资|奖金|年终奖|提成|绩效|津贴|补贴|补助|分红|股息|利息|奖学金|退休金|养老金|稿费|外快|退税|收益|公积金.{0,4}(?:提|取)|[提取]公积金";
    reimbursed = r"报销|(?:公司|单位|医保)报";
    // 「收到客户订金」「收了同事加油费」「卖了去年买的相机」里的订、加油、买说的是收来的钱和卖掉的东西，
    // 要说了「买了」「付了」，或拿着钱去买，才是花钱。
    bought = r"(?:买|付|交|缴|充|订|吃|喝|加|点|打)了|花(?:了|掉)|(?:红包|钱|款|金)(?:就|去|来|后|用来|拿去)*(?:买|交|缴|充|请|吃|喝|付(?:$|[^款]))";
    taking = r"^(?:收|领|挣|赚|抢|捡|中|赢|返)";
    owed = r"(?:款|金|费|钱|租|息|账|红包)$";
    traded = r"买(?:$|[^的])|请[^#]{1,8}[吃喝]";
    // 收入的说法后面又说了这些，是拿钱去花：「发工资请同事喝奶茶」「收到货付了尾款」。
    spending = r"买|付|花[了掉费钱]|交(?:$|[^易通流警])|缴|请|充|吃(?:$|[^的])|喝(?:$|[^的])|订|打车|加油";
    // 说的不是进账：渠道名称里的「支付」、以后才报的账、补贴后的价钱、拿什么钱来花。
    aimless = r"支付宝|微信支付|(?:可以?|能|要|待|等|没法?|不)(?:找?(?:公司|单位))?报销?|(?:国家|政府|平台)?补贴(?:之?后|完|下来)|用了?(?:年终奖|工资|奖金|红包|压岁钱|退休金|公积金)";
    relatives = r"(?:^|[^给帮替为和跟我爸妈舅叔哥姐])(?:我|咱|俺)?(?:爸妈|爸爸?|妈妈?|父母|家里人?|爷爷|奶奶|外公|外婆|姥姥|姥爷|公司|单位|老板|领导|客户|甲方|对方|老公|老婆|对象|[男女]朋友|丈母娘|岳父|岳母|公公|婆婆|舅舅?|舅妈|叔叔?|姑姑|姑妈|姨妈|大伯|哥哥?|姐姐?|弟弟|妹妹|儿子|女儿|亲戚|朋友|同事|同学|小[^给我]|老[^给我])(?:给|发|打|转|还)(?:了|的|来|过来)";
    payers = r"(?:^|[^给帮替为和跟同陪请])(?:客户|顾客|甲方|买家|租客|房客|学生|家长)(?:给|付|打|转|交|结|支付)(?:了|的|来|过来)|理赔|保险(?:公司)?赔";
    payees = r"(?:房东|物业|学校|中介|师傅|司机|店家|商家|[店场院])收了$";
    // 外卖、买卖、卖场里的「卖」不是卖东西。
    sold = r"(?:^|[^外专小拍买售贩变叫贱倒热甩义])卖(?:$|[^部场点相萌家的])";
    charged = r"手续费|运费|邮费|快递费|年费";
    // 借还款、存取现和理财买卖不算收支，与转账一样留给本人确认。
    // 鼠标垫、鞋垫、内存、寄存和「转了两趟地铁」不是。
    moving = r"(?:信用卡|花呗|白条|借呗|贷款)还|(?:公司|单位)报|转(?:了(?:$|[^0-9一二两三四五六七八九十几趟圈])|来|给|我|他|她|过来|过去|到|进|出|钱|#)|还(?:了|给)?(?:信用卡|花呗|白条|借呗|贷款|钱|欠款|账单)|还(?:了|给)[^#车房]{0,6}#|还[^有要买#][^买#]{0,7}钱(?:$|[^包])|还我|给[^#]{1,6}转|借(?:给|了|出|走|钱|#)|垫(?:了|付|钱)|(?:^|[先我代])垫#|[帮替给][^买鞋床#]{1,5}垫#|取(?:了)?(?:现|钱|款|#)|提现|买(?:了|点|些)?(?:基金|股票|理财|黄金)|定投|赎回|(?:^|[^内寄储库保])存(?:了)?(?:钱|款|银行|定期|活期|到|进|入|#)";
    outgoing = r"转(?:给|了|出|账给)|借给|借出|借了?#给|垫|还(?:给|了)";
    given = r"^(?:给(.{1,8}?)转(?:了|账|钱)?|转(?:出|账)给(.+))$";
    sender = r"^(.{1,8}?)(?:给我转|转给?我|转)(?:了|账|钱)?$";
    repaid = r"^还?(.{0,4}(?:信用卡|花呗|白条|借呗|贷款))还?$";
}

/// 收支方向以原话为准：先看紧挨金额的动词，再看整段。没说时为空，按支出记。
fn flow(piece: &Piece) -> Option<&'static str> {
    let (lead, text) = (&*piece.lead, &*piece.raw);
    // 「停车收了十五」「房东收了两千」是被收费。
    let billed = || {
        lead.ends_with("收了")
            && (payees.is_match(lead) || category::semantic("expense", &piece.words).is_some())
    };
    let earned = |pattern: &Regex, uses: &Regex| {
        pattern.find_iter(text).last().is_some_and(|found| {
            let rest = match found.as_str().strip_suffix(spot) {
                Some(inside) => inside,
                // 说在金额后面的，看整段。
                None => text[found.end()..]
                    .split_once(spot)
                    .map_or(text, |(rest, _)| rest),
            };
            let noun = taking.is_match(found.as_str()) && owed.is_match(rest);
            !bought.is_match(rest) && (noun || !uses.is_match(rest))
        })
    };
    let (mine, back) = (toMe.is_match(text), returned.is_match(text));
    let gift = relatives.is_match(text) || reimbursed.is_match(text);
    let rules = [
        (refunded.is_match(text), "expense"),
        (gotBack.is_match(lead), "refund"),
        (payers.is_match(text), "income"),
        (handedOver.is_match(lead), "expense"),
        (back && (mine || !charged.is_match(text)), "refund"),
        (mine, "income"),
        (payroll.is_match(text) || billed(), "expense"),
        (
            gift || earned(&incoming, &spending) || earned(&sold, &traded),
            "income",
        ),
    ];
    let found = rules.into_iter().find(|(said, _)| *said);
    found.map(|(_, kind)| kind)
}

// ---- 配对 ----

/// 一笔账，或一段还没等到金额的话。
#[derive(Clone, Default)]
struct Piece {
    amount: Option<Amount>,
    change: i64,
    /// 说到的优惠合计。
    aside: i64,
    words: String,
    /// 去掉时间和账户的原话，用来判断方向。
    raw: String,
    /// 原话里金额之前的部分。
    lead: String,
    when: When,
    account: Option<String>,
    merchant: Option<&'static str>,
    counts: Vec<(i64, String)>,
    /// 用途说在金额后面。
    trailing: bool,
    /// 「都是微信付的」说的是前面每一笔。
    every: bool,
}

impl Piece {
    fn cents(&self) -> i64 {
        let Some(amount) = &self.amount else { return 0 };
        let change = Some(self.change).filter(|change| *change < amount.cents);
        let single = |unit: &&String| amount.rank == Rank::Each && !"人期月年".contains(&**unit);
        let count = amount.unit.as_ref().filter(single).and_then(|unit| {
            let same = |(n, name): &&(i64, String)| name == unit && *n > yuan;
            self.counts.iter().find(same)
        });
        let price = amount.cents - change.unwrap_or(0);
        let total = price.saturating_mul(count.map_or(yuan, |(n, _)| *n)) / yuan;
        if total > most { price } else { total }
    }

    /// 没说用途，或只说了数量。
    fn bare(&self) -> bool {
        self.words.is_empty() || vague(&self.words)
    }

    fn rank(&self) -> Option<Rank> {
        self.amount.as_ref().map(|amount| amount.rank)
    }

    /// 补上另一段说到的账户和商户，已有的不改。
    fn borrow(&mut self, other: &Self) {
        self.account = self.account.take().or_else(|| other.account.clone());
        self.merchant = self.merchant.or(other.merchant);
    }

    /// 并入前后分句，两段说的是同一笔。
    fn join(&mut self, other: Self) {
        self.borrow(&other);
        self.when.fill(&other.when);
        self.change = self.change.max(other.change);
        self.counts.extend(other.counts);
        self.raw = format!("{},{}", self.raw, other.raw);
    }
}

pattern! {
    // 下一笔自己的动词：「话费交了五百」里的「交了」。
    ownVerb = concat!(r"(?:又|再|还有|还|然后|和|跟|、|,)*(?:(?:给|帮|替)[^给帮替#]{1,4})?(?:又|再)?(?:[", acts!(), r"]了?)?(?:又|再|还有|和|跟|、|,)*$");
    starter = r"早餐|早饭|午饭|午餐|晚饭|晚餐|夜宵|打车|坐车|地铁|公交|停车|加油|买|吃|喝|点外卖|外卖|看电影|充|交|缴|洗|修|寄|订|剪|理发|看病|话费|房租|[水电网]费|奶茶|咖啡|水果|零食|还有|又|再|然后|另外";
    onset = r"^(?:早[餐饭]|午[餐饭]|晚[餐饭]|夜宵|打车|坐车|地铁|公交|停车|加油|买|吃|喝|点?外卖|看电影|理发|看病|话费|房租|[水电网]费|奶茶|咖啡)";
    everyone = r"^(?:[^\w]|这)*(?:都|全|全部|全都)是?";
    fresh = r"又|另外|还有|再";
    // 「三十，不对，是三十五」以后说的为准。
    slip = r"不对|说错|错了|口误|更正|记错";
    outlet = r"超市|市场|商场|商城|店|逛|采购|购物|买东西";
}

/// 一个分句里有几个金额就分成几段，每段带上属于它的文字。
fn split(text: &str, scene: &Scene, eager: bool) -> Vec<Piece> {
    let mut tokens = lex(text, scene, eager);
    if !eager {
        weed(text, &mut tokens);
    }
    let within = |range: &Range<usize>| {
        let (start, end) = (range.start, range.end);
        tokens
            .iter()
            .filter(move |token| token.span.start >= start && token.span.end <= end)
    };
    let words = |range: Range<usize>| remains(text, &tokens, range, false);
    let money: Vec<&Token> = tokens.iter().filter(|token| token.priced()).collect();
    let trailing = money
        .last()
        .is_some_and(|last| !polish(&words(last.span.end..text.len())).is_empty());
    let mut cuts = vec![0];
    for pair in money.windows(2) {
        let gap = pair[0].span.end..pair[1].span.start;
        let lead = words(cuts[cuts.len() - 1]..pair[0].span.start);
        let lead = polish(&lead);
        // 通常用途在前、金额在后，到金额和紧跟的账户为止。
        let paid = |token: &&Token| {
            token.span.start == gap.start && matches!(token.mark, Mark::Account(_))
        };
        let mut stop = within(&gap)
            .find(paid)
            .map_or(gap.start, |token| token.span.end);
        let between = &text[stop..gap.end];
        // 「三百六的衣服打五折」的衣服跟着前面的金额，「给妈妈五百给爸爸三百」的爸爸不跟。
        let ahead = if lead.is_empty() {
            trailing || between.starts_with('的')
        } else {
            dangling.is_match(lead) && !between.starts_with('给')
        };
        if ahead {
            // 金额在前、用途在后，到下一笔自己的动词或时间为止。
            stop += if trailing {
                let verb = ownVerb.find(between).map_or(between.len(), |m| m.start());
                let close = |token: &&Token| {
                    matches!(token.mark, Mark::When(_))
                        && polish(&text[token.span.end..gap.end]).chars().count() < 2
                };
                let time = within(&(stop..gap.end)).rfind(close);
                time.map_or(verb, |time| verb.min(time.span.start - stop))
            } else {
                let mut begins = starter.find_iter(between).map(|m| m.start());
                begins
                    .find(|at| !polish(&between[..*at]).is_empty())
                    .unwrap_or(between.len())
            };
        }
        cuts.push(stop);
    }
    cuts.push(text.len());
    let build = |range: Range<usize>| {
        let mut piece = Piece::default();
        let mut end = range.start;
        for token in within(&range) {
            match &token.mark {
                Mark::Money(amount) => {
                    piece.amount = Some(amount.clone());
                    end = token.span.end;
                }
                Mark::Change(cents) => piece.change = *cents,
                Mark::Aside(cents) => piece.aside = piece.aside.saturating_add(*cents),
                Mark::When(when) => piece.when.fill(when),
                Mark::Account(name) => piece.account = piece.account.take().or(Some(name.clone())),
                Mark::Count(n, unit) => piece.counts.push((*n, unit.clone())),
            }
        }
        piece.every = everyone.is_match(&text[end..range.end]);
        let raw = remains(text, &tokens, range.clone(), true);
        piece.raw = aimless.replace_all(&raw, "").into_owned();
        piece.lead = piece.raw.split(spot).next().unwrap_or_default().to_owned();
        let mut line = words(range.clone());
        // 「面包十二和牛奶六块」「昨天和前天打车」的「和」只是连着说，「和同事打车」的要留着。
        let serial = range.start > 0
            && line
                .split(spot)
                .next()
                .is_some_and(|head| dangling.is_match(head));
        if let Some(rest) = line.strip_prefix(['和', '跟'])
            && (serial || rest.starts_with(act) || number(rest).is_some())
        {
            line = rest.to_owned();
        } else if let Some(rest) = line.strip_prefix('加')
            && range.start > 0
            && !rest.starts_with(['油', '了', '班', '餐'])
        {
            line = rest.to_owned();
        }
        let (merchant, line) = shop(&line);
        let (head, rest) = line.split_once(spot).unwrap_or((&line, ""));
        piece.words = phrase(head, rest);
        piece.trailing = polish(head).is_empty();
        // 只说了店名：「在海底捞花了四百八」「去迪士尼玩花了八百」。
        if let Some(name) = merchant.filter(|_| piece.amount.is_some())
            && (piece.words.is_empty() || terse(&piece.words))
        {
            piece.words = name.to_owned();
        }
        piece.merchant = merchant;
        piece
    };
    cuts.windows(2).map(|cut| build(cut[0]..cut[1])).collect()
}

/// 一开头就是认得的用途或消费动词。「提排骨」的排骨前面还有量词，不算。
fn begins(text: &str) -> bool {
    let known = |from: usize, to: usize| {
        let word: String = text.chars().take(to).skip(from).collect();
        let name = category::semantic("expense", &word);
        name.or(category::casual("expense", &word)).is_some()
    };
    text.starts_with(act) || known(0, 2) || known(0, 3) && !known(1, 3)
}

/// 用途说得有多具体：通用用途最具体，其次是口语里的用途，再次是带消费动词的。
fn weight(words: &str) -> u8 {
    let any = |test: fn(&str, &str) -> Option<&'static str>| {
        test("expense", words).or(test("income", words)).is_some()
    };
    if any(category::semantic) {
        3
    } else if any(category::homely) {
        2
    } else {
        u8::from(words.starts_with(act))
    }
}

/// 没有另说用途的金额是不是在补充上一笔：先报原价再说实付，先说单价再说一共。
fn same(bill: &Piece, piece: &Piece) -> bool {
    let (Some(old), Some(new)) = (&bill.amount, &piece.amount) else {
        return false;
    };
    let agree = flow(bill)
        .zip(flow(piece))
        .is_none_or(|(old, new)| old == new);
    let later = piece.when.stated() && piece.when != bill.when;
    let better =
        new.rank == Rank::Each || new.rank >= Rank::Paid || new.rank > old.rank && !bill.trailing;
    // 「衬衫一百五，两件三百」是单价和总价，「苹果15，五千九百九十九」的 15 是型号。
    let whole = |(count, _): &(i64, String)| old.cents.saturating_mul(*count) / yuan == new.cents;
    let model = !old.clear && old.cents < 10_000 && old.cents.saturating_mul(10) <= new.cents;
    let again = new.cents == old.cents || better || model || piece.counts.iter().any(whole);
    agree && !later && !fresh.is_match(&piece.lead) && again
}

/// 口头报总数常取个整，差一成以内算同一个数。
fn near(total: i64, sum: i64) -> bool {
    (total - sum).abs() <= total / 10
}

/// 先报总数再逐项说：「今天花了三百多，吃饭一百二，买鞋两百一」的三百多不另记。
fn heading(first: &Piece, rest: &[Piece]) -> bool {
    let Some(amount) = &first.amount else {
        return false;
    };
    let (total, sum) = (first.cents(), rest.iter().map(Piece::cents).sum());
    let itemized = rest.len() > 1 && amount.rank >= Rank::Spent;
    if first.bare() {
        let close = near(total, sum) || (total..total / 3 * 4).contains(&sum);
        return total == sum && amount.total || itemized && close;
    }
    // 「去超市花了一百二，牛奶六十，面包六十」里的超市只是地方。
    let place = first.merchant.is_some() || outlet.is_match(&first.words);
    itemized && total == sum && place
}

/// 逐段把用途、时间、账户配给金额。
#[derive(Default)]
struct Pairing {
    bills: Vec<Piece>,
    /// 说了用途或时间，还没等到金额。
    held: Option<Piece>,
    /// 刚说错了，下一个金额改的是上一笔。
    amend: bool,
}

impl Pairing {
    /// 没有金额的一段：补充上一笔，或留给下一笔。
    fn wait(&mut self, mut piece: Piece, last: bool) {
        let bare = piece.bare() || terse(&piece.words);
        let sole = self.held.as_ref().is_none_or(|held| held.words.is_empty());
        let Some(bill) = self.bills.last_mut() else {
            return self.hold(piece, bare);
        };
        let unit = bill.amount.as_ref().and_then(|amount| amount.unit.as_ref());
        if slip.is_match(&piece.raw) {
            self.amend = true;
        } else if bare && piece.every {
            for bill in &mut self.bills {
                bill.borrow(&piece);
                bill.when.fill(&piece.when);
            }
        } else if unit.is_some_and(|unit| piece.counts.iter().any(|(_, name)| name == unit)) {
            bill.join(piece); // 两百一节，上了四节
        } else if !bare && sole && bill.words.is_empty() {
            bill.words = std::mem::take(&mut piece.words); // 花了三十五，中午吃的麦当劳
            bill.trailing = true;
            bill.join(piece);
        } else if bare && sole && (last || !piece.when.stated()) {
            bill.join(piece); // 午饭三十五，微信付的
        } else {
            self.hold(piece, bare);
        }
    }

    fn hold(&mut self, mut piece: Piece, bare: bool) {
        if let Some(mut old) = self.held.take() {
            if dangling.is_match(&old.words) {
                old.words += &piece.words; // 和朋友，吃烧烤
            } else if !bare && weight(&piece.words) >= weight(&old.words) {
                old.words = std::mem::take(&mut piece.words);
            }
            // 后说的时间更近，先用它。
            piece.when.fill(&old.when);
            old.when = piece.when;
            old.join(piece);
            piece = old;
        }
        self.held = Some(piece);
    }

    /// 有金额的一段：另起一笔，或改写上一笔的金额。
    fn settle(&mut self, mut piece: Piece, amount: Amount) {
        let amend = std::mem::take(&mut self.amend) || slip.is_match(&piece.lead);
        if let Some(bill) = self.bills.last_mut().filter(|_| amend) {
            bill.amount = Some(amount);
            if !piece.words.is_empty() {
                bill.words = std::mem::take(&mut piece.words);
            }
            return bill.join(piece);
        }
        let context = self.held.take().unwrap_or_default();
        // 「电视 4299 以旧换新减 500 实付 3799」对得上数，中间说的是怎么减的。
        let off = piece.aside.saturating_add(context.aside);
        let agreed = |bill: &&mut Piece| off > 0 && bill.cents() - off == amount.cents;
        if let Some(bill) = self.bills.last_mut().filter(agreed) {
            bill.amount = Some(amount);
            bill.lead = std::mem::take(&mut piece.lead);
            return bill.join(piece);
        }
        let weak = ["退款", "买东西", "卖东西"].contains(&&*piece.words) || terse(&piece.words);
        let bare = piece.bare() || weak && !context.words.is_empty();
        // 「看电影，两张票九十八」的用途在前一句。
        let partial = || {
            number(&piece.words).is_some()
                && weight(&piece.words) == 0
                && weight(&context.words) > 0
        };
        if !context.words.is_empty() && (bare || partial()) {
            piece.words = context.words.clone();
            piece.raw = format!("{},{}", context.raw, piece.raw);
            piece.join(Piece {
                raw: String::new(),
                ..context
            });
            return self.bills.push(piece);
        }
        piece.borrow(&context);
        piece.when.fill(&context.when);
        if bare && amount.total && self.bills.len() > 1 {
            return self.sum(amount);
        }
        let Some(bill) = self.bills.last_mut().filter(|_| bare) else {
            return self.bills.push(piece);
        };
        // 「两件衣服，一件三百一件两百」各是一笔，不再乘件数。
        let apart = bill
            .amount
            .as_ref()
            .is_some_and(|old| old.unit == amount.unit && old.cents != amount.cents);
        if let Some(unit) = amount.unit.as_ref().filter(|_| apart) {
            bill.words = once(&bill.words, unit);
            piece.words = bill.words.clone();
            bill.counts.clear();
            piece.counts.clear();
            return self.bills.push(piece);
        }
        if same(bill, &piece) {
            // 「总共一百六，一人八十」记自己那份。
            let own = amount.unit.as_deref() == Some("人")
                && bill.amount.as_ref().is_some_and(|old| old.total);
            if own || bill.rank().is_none_or(|rank| amount.rank >= rank) {
                bill.amount = Some(amount);
                bill.lead = std::mem::take(&mut piece.lead);
            }
            return bill.join(piece);
        }
        // 「周一打车二十，周二三十」「中午吃饭三十五，晚上八十」的用途不再重复说。
        let (old, new) = (&bill.when, &piece.when);
        let another = old.day.zip(new.day).is_some_and(|(old, new)| old != new)
            || old.slot.zip(new.slot).is_some_and(|(old, new)| old != new);
        if piece.words.is_empty() && another && meal(&bill.words).is_none() {
            piece.words = bill.words.clone();
        }
        self.bills.push(piece);
    }

    /// 合计和前面几笔对得上时不重复记。对不上时以合计为准，并成一笔。
    fn sum(&mut self, amount: Amount) {
        if near(amount.cents, self.bills.iter().map(Piece::cents).sum()) {
            return;
        }
        let mut merged = self.bills.remove(0);
        for bill in self.bills.drain(..) {
            merged.words = format!("{}、{}", merged.words, bill.words);
            merged.join(bill);
        }
        merged.words = merged.words.trim_matches('、').to_owned();
        merged.amount = Some(amount);
        self.bills.push(merged);
    }

    fn finish(mut self) -> Vec<Piece> {
        if let (Some(rest), Some(bill)) = (self.held, self.bills.last_mut()) {
            if rest.words.is_empty() {
                bill.join(rest);
            } else {
                bill.borrow(&rest);
            }
        }
        // 去掉总数，它的时间和账户归各项。
        if let [first, rest @ ..] = &mut self.bills[..]
            && heading(first, rest)
        {
            for bill in rest.iter_mut() {
                bill.borrow(first);
                bill.when.fill(&first.when);
            }
            self.bills.remove(0);
        }
        self.bills
    }
}

fn compose(clauses: &[&str], scene: &Scene) -> Vec<Piece> {
    let texts: Vec<String> = clauses.iter().map(|clause| squeeze(clause)).collect();
    let mut groups: Vec<_> = texts.iter().map(|text| split(text, scene, false)).collect();
    for index in 0..groups.len() {
        // 「20000毫安的充电宝，花了一百二」的前一个数是名称，后面没有单独报出的金额时才当成钱。
        let named = groups
            .get(index + 1)
            .and_then(|next| next.first())
            .is_some_and(|next| next.amount.is_some() && next.bare());
        let vain = groups[index].iter().all(|piece| piece.amount.is_none());
        if vain && !named && !scene.strict {
            groups[index] = split(&texts[index], scene, true);
        }
    }
    let count = groups.iter().map(Vec::len).sum::<usize>();
    let mut pairing = Pairing::default();
    for (index, piece) in groups.into_iter().flatten().enumerate() {
        let shared = piece.every.then(|| piece.clone());
        match piece.amount.clone() {
            Some(amount) => pairing.settle(piece, amount),
            None => pairing.wait(piece, index + 1 == count),
        }
        if let Some(shared) = shared {
            for bill in &mut pairing.bills {
                bill.borrow(&shared);
            }
        }
    }
    let mut bills = pairing.finish();
    if scene.strict {
        bills.retain(|bill| bill.rank() > Some(Rank::Each));
    }
    let mut last = When::default();
    for bill in &mut bills {
        // 「昨晚夜宵」按夜宵，「晚上八点吃早餐」仍按晚上。
        if bill.when.clock.is_none() || bill.when.slot.is_none() {
            bill.when.slot = meal(&bill.words).or(bill.when.slot);
        }
        bill.when.inherit(&last);
        last = bill.when;
    }
    bills
}

// ---- 入口 ----

/// 一次最多解析的笔数，与文字录入一致。
const limit: usize = 100;
/// 一个分句的最多字数。正常说话到不了，长篇粘贴逐字匹配太慢。
const longest: usize = 1_000;

/// 账本里近期用过的账户名。说到时优先用本人原来的写法。
pub(super) fn accounts(db: &Connection) -> Result<Vec<String>> {
    // 只按时间索引取最近的记录，账本再大也不全表读取。
    let mut statement = db
        .prepare_cached(
            "select distinct account from (select account from lifeEntries order by at desc limit 2000)
             where account is not null limit 100",
        )
        .map_err(database::error)?;
    statement
        .query_map([], |row| row.get(0))
        .map_err(database::error)?
        .collect::<rusqlite::Result<_>>()
        .map_err(database::error)
}

fn scene(accounts: &[String], now: DateTime<Local>, strict: bool) -> Scene {
    let own = accounts
        .iter()
        .map(|name| (squeeze(name), name.clone()))
        .filter(|(key, _)| key.chars().count() > 1)
        .collect();
    Scene {
        now: now.naive_local(),
        own,
        strict,
    }
}

fn entry(bill: &Piece, body: &str, now: DateTime<Local>) -> Result<LifeEntry> {
    let mut direction = flow(bill);
    let kind = direction.unwrap_or("expense");
    let moves = kind != "refund"
        && !charged.is_match(&bill.raw)
        && (category::transferText(&bill.raw) || moving.is_match(&bill.raw));
    let mut words = bill.words.clone();
    if kind == "refund" && !words.is_empty() {
        words = undone.replace(&words, "$1退款").into_owned();
        // 「退了件衣服退款两百」只留一个「退」。
        if let Some(goods) = words
            .strip_suffix("退款")
            .filter(|goods| goods.starts_with('退'))
        {
            words = goods.to_owned();
        } else if !words.contains('退') {
            words += "退款";
        }
    }
    if moves {
        let own = repaid.is_match(&words);
        direction = direction.or((!own && outgoing.is_match(&bill.raw)).then_some("expense"));
        for (pattern, name) in [
            (&given, "转给$1$2"),
            (&sender, "$1转账"),
            (&repaid, "$1还款"),
        ] {
            words = pattern.replace(&words, name).into_owned();
        }
        if words.ends_with('取') && !words.ends_with("提取") {
            words.push('现');
        }
    }
    // 补完「退款」「转账」这些字再截断，免得超出长度存不下。
    let words: String = words.chars().take(100).collect();
    let title = match kind {
        _ if !words.is_empty() => &words,
        "refund" => "退款",
        _ if moves => "转账",
        "income" => "收入",
        _ => "支出",
    };
    let local = now.naive_local();
    let at = Some(bill.when.settle(local)).filter(|at| *at != local);
    let at = at
        .and_then(|at| Local.from_local_datetime(&at).earliest())
        .unwrap_or(now);
    let mut item = capture::base(kind, title, at.timestamp_millis())?;
    item.body = Some(body.to_owned());
    item.cents = Some(bill.cents());
    item.merchant = bill.merchant.map(str::to_owned);
    item.account = bill.account.clone();
    item.purpose = (!words.is_empty()).then_some(words);
    if moves {
        // 与文字录入一致：转账只保留方向线索，由本人确认。
        item.pending = Some(true);
        item.direction = direction.map(str::to_owned);
    }
    Ok(item)
}

/// 「记一笔」的整句口述，至少一笔。
pub(super) fn bills(
    text: &str,
    accounts: &[String],
    now: DateTime<Local>,
) -> Result<Vec<LifeEntry>> {
    let text = text.trim();
    if text.is_empty() || text.len() > 64 * 1024 {
        return Err(TurnError::bad("请填写有效的记录内容"));
    }
    let clauses = clauses(text);
    if clauses
        .iter()
        .any(|clause| clause.chars().count() > longest)
    {
        return Err(TurnError::bad("一次说得太长，请分几次说"));
    }
    let bills = compose(&clauses, &scene(accounts, now, false));
    if bills.is_empty() {
        return Err(TurnError::bad(if abroad.is_match(text) {
            "外币请在表单里按人民币填写"
        } else {
            "没听出金额，再说一次"
        }));
    }
    if bills.len() > limit {
        return Err(TurnError::bad("一次最多解析 100 条记录"));
    }
    bills.iter().map(|bill| entry(bill, text, now)).collect()
}

pattern! {
    // 备忘里这些说法不是已经发生的收支。
    tentative = r"[^需]要(?:大概|差不多|将近)?[0-9一二两三四五六七八九十百¥]|预算|预计|打算|准备|想|计划|大概[有要]|截止|金额|说|每[位个张小]|如果|要是|假如|需要|得要|还差|还欠|欠|以内|以上|以下|至少|最多|最低|起步|每月|每年|每天|每周|一个月|一年|一天|报价|标价|定价|售价|市价|价格|单价|估计|听说|据说|涨|降|打折|便宜|优惠|减免|省|多少|[吗?]|没花|没付|没交|还没|未付|不用|不花|免费|别忘|记得|提醒|要交|要付|该交|该付|待付|明[天早晚年]|后天|下周|下个?月|目标|月薪|年薪|房价|值";
    // 备忘里还说了期限的，多半还没付。
    due = r"截止|到期|之前|以前";
    // 别人或公司的收支不记在本人账上。
    stranger = r"(?:^|[^给帮替为和跟同陪请我])(?:(?:[他她它]们?|人家|别人|对方|老板|领导|邻居|朋友|同事|同学|[小老][张王李赵刘陈杨黄周吴徐孙胡朱高林何郭马罗])[^我给]{0,8}|(?:公司|单位)[^我给楼门食附旁对里]{0,4})(?:花|付|买|赚|挣|交|赢|亏|卖|用|赔|罚)";
    // 「收到红包两百」没带单位，也没紧挨着动词，但确实是一笔。
    evident = r"(?:花|付|收|交|充|退|还|转|卖|给|缴|扣|借)了|收到|支付|到账|退款|报销";
}

/// 备忘里的一个分句：自己带着用途和金额、确实已经收付的为真，只补充账户或合计的为假，其余为空。
/// open 表示这条备忘里还说了期限。
fn certain(line: &str, open: bool, scene: &Scene) -> Option<bool> {
    let text = squeeze(line);
    if text.chars().count() > longest || tentative.is_match(&text) || stranger.is_match(&text) {
        return None;
    }
    let pieces = split(&text, scene, false);
    if pieces.iter().all(|piece| piece.words.is_empty()) {
        let said = |piece: &Piece| piece.amount.is_some() || piece.account.is_some();
        return pieces.iter().any(said).then_some(false);
    }
    // 有收付动词，或带着单位说的是消费，才算明确的收支。
    let sound = |piece: &Piece| {
        // 百万以上的更像是在说公司或新闻里的数字。
        let own = |amount: &&Amount| amount.rank > Rank::Each && amount.cents < 100_000_000;
        let Some(amount) = piece.amount.as_ref().filter(own) else {
            return false;
        };
        let (ends, paid) = (piece.raw.ends_with(spot), piece.account.is_some());
        let known = paid || amount.rank >= Rank::Paid || weight(&piece.words) > 0;
        evident.is_match(&piece.raw) && (amount.clear || ends)
            || known && !open && amount.clear && (ends || paid || piece.trailing)
    };
    pieces.iter().any(sound).then_some(true)
}

/// 通用录入里没被认出、只当备忘的分句，再按口语找一遍账单。其余记录和拿不准的备忘原样返回。
pub(super) fn promote(
    rows: Vec<LifeEntry>,
    accounts: &[String],
    now: DateTime<Local>,
) -> Vec<LifeEntry> {
    let scene = scene(accounts, now, true);
    let mut output = Vec::with_capacity(rows.len());
    for row in &rows {
        let found = Some(row).filter(|row| row.kind == "note");
        let found = found.and_then(|note| sift(note.body.as_deref()?, &scene, now));
        output.extend(found.unwrap_or_else(|| vec![row.clone()]));
    }
    // 长篇记录里的账单太多时仍按备忘保存。
    if output.len() > limit { rows } else { output }
}

/// 一条备忘拆成账单和剩下的文字，按原来的先后。没有账单，或有一笔不合法时为空。
fn sift(body: &str, scene: &Scene, now: DateTime<Local>) -> Option<Vec<LifeEntry>> {
    let lines = clauses(body);
    let open = due.is_match(body);
    let kinds: Vec<_> = lines
        .iter()
        .map(|line| certain(line, open, scene))
        .collect();
    if !kinds.contains(&Some(true)) {
        return None;
    }
    let (mut output, mut index) = (Vec::new(), 0);
    while index < lines.len() {
        // 连着的账单，连同后面只说了账户、合计的分句一起解析，其余文字仍是一条备忘。
        let billed = kinds[index] == Some(true);
        let same = |kind: &&Option<bool>| kind.map_or(!billed, |sure| billed || !sure);
        let end = index + kinds[index..].iter().take_while(same).count();
        let from = lines[index].as_ptr() as usize - body.as_ptr() as usize;
        let last = lines[end - 1];
        let text = &body[from..last.as_ptr() as usize - body.as_ptr() as usize + last.len()];
        if billed {
            let bills = compose(&lines[index..end], scene);
            for bill in Some(bills).filter(|bills| !bills.is_empty())? {
                let item = entry(&bill, text, now).ok()?;
                category::validate(&item).ok()?;
                calendar::validate(&item).ok()?;
                output.push(item);
            }
        } else {
            output.push(capture::note(text, now.timestamp_millis()).ok()?);
        }
        index = end;
    }
    Some(output)
}
