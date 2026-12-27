//! 换内核或新开线程时的历史交接：按预算从最近往前取原文。Bot 单聊与 Science 单聊共用，行格式为 `{ role, text }`。
use serde_json::Value;

// 预留交接提示和角色标签空间。估算按常见中英文输入，不将文本字节数当作 token 数。
pub(crate) const historyBudget: usize = 3900;

pub(crate) fn estimate(text: &str) -> usize {
    text.bytes().filter(u8::is_ascii).count().div_ceil(4)
        + text.chars().filter(|c| !c.is_ascii()).count()
}

pub(crate) fn cost(lines: &[Value]) -> usize {
    lines
        .iter()
        .map(|line| estimate(line["text"].as_str().unwrap_or_default()) + 8)
        .sum()
}

fn tail(text: &str, budget: usize) -> &str {
    let mut ascii = 0;
    let mut other = 0;
    for (index, ch) in text.char_indices().rev() {
        if ch.is_ascii() {
            ascii += 1usize;
        } else {
            other += 1;
        }
        if ascii.div_ceil(4) + other > budget {
            return &text[index + ch.len_utf8()..];
        }
    }
    text
}

pub(crate) fn render(lines: &[Value], limit: usize) -> String {
    let mut remaining = limit;
    let mut parts = Vec::new();
    for line in lines.iter().rev() {
        if remaining <= 8 {
            break;
        }
        let text = line["text"].as_str().unwrap_or_default();
        let shown = tail(text, remaining - 8);
        parts.push(format!(
            "{}: {}{}",
            line["role"].as_str().unwrap_or_default(),
            if shown.len() < text.len() { "…" } else { "" },
            shown
        ));
        remaining = remaining.saturating_sub(estimate(shown) + 8);
        if shown.len() < text.len() {
            break;
        }
    }
    parts.reverse();
    parts.join("\n")
}
