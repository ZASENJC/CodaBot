//! 内核的澄清问题逐题转成普通提问卡。它们不能创建授权、提取长期记忆或改变权限模式。
use anyhow::Result;
use async_trait::async_trait;
use coda_local_kernel::acp::api::AcpElicitRequest;
use serde_json::{Value, json};

struct Field {
    key: String,
    prompt: String,
    choices: Vec<(String, Value)>,
    /// 多选题的全部选项；提问卡一次只能选一个，所以改为写下来。
    several: Vec<String>,
    other: Option<String>,
}

fn label(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty() && text.len() <= 1024).then(|| text.to_owned())
}

// 仅转换有限的普通文本、枚举和布尔值。嵌套表单、凭据字段和 URL 挑战交还 CLI。
fn fields(schema: &Value) -> Option<Vec<Field>> {
    if schema["type"] != "object" {
        return None;
    }
    let properties = schema.get("properties")?.as_object()?;
    if properties.is_empty() || properties.len() > 16 {
        return None;
    }
    let mut out = Vec::new();
    for (key, item) in properties {
        let title = label(item["title"].as_str().unwrap_or(key))?;
        let description = item["description"].as_str().unwrap_or("");
        if description.len() > 1024 {
            return None;
        }
        let prompt = match label(description) {
            Some(extra) if extra != title => format!("{title}\n{extra}"),
            _ => title,
        };
        let id = format!("{key} {prompt}").to_lowercase();
        if key.len() > 128
            || [
                "password",
                "passwd",
                "secret",
                "token",
                "api key",
                "apikey",
                "api_key",
                "密码",
                "密钥",
                "验证码",
                "口令",
            ]
            .iter()
            .any(|s| id.contains(s))
            || item.get("format").is_some()
            || item.get("$ref").is_some()
            || item["writeOnly"] == true
        {
            return None;
        }
        // 先检查所有字段，包括 Codex 生成的可选自由回答。通过后才与主问题合并。
        if key.strip_suffix("_other").is_some_and(|name| {
            properties
                .get(name)
                .is_some_and(|it| it["oneOf"].is_array() || it["type"] == "array")
        }) {
            if item["type"] != "string" || item.get("enum").is_some() || item.get("oneOf").is_some()
            {
                return None;
            }
            continue;
        }
        let mut several = Vec::new();
        let mut choices = match item["type"].as_str()? {
            "array" => {
                let options = item["items"]["anyOf"].as_array()?.iter();
                several = options.map(|it| label(it["const"].as_str()?)).collect::<Option<Vec<_>>>()?;
                if several.is_empty() || several.len() > 24 {
                    return None;
                }
                vec![]
            }
            "boolean" => vec![("是".into(), json!(true)), ("否".into(), json!(false))],
            "string" => {
                if let Some(values) = item.get("oneOf") {
                    values
                        .as_array()?
                        .iter()
                        .map(|it| {
                            let value = it["const"].as_str()?;
                            Some((label(it["title"].as_str().unwrap_or(value))?, json!(value)))
                        })
                        .collect::<Option<Vec<_>>>()?
                } else if let Some(values) = item.get("enum") {
                    values
                        .as_array()?
                        .iter()
                        .map(|value| Some((label(value.as_str()?)?, value.clone())))
                        .collect::<Option<Vec<_>>>()?
                } else {
                    vec![]
                }
            }
            _ => return None,
        };
        if choices.len() > 24
            || choices
                .iter()
                .enumerate()
                .any(|(i, (s, _))| choices[..i].iter().any(|(k, _)| k == s))
        {
            return None;
        }
        let other = format!("{key}_other");
        let written = properties.get(&other).is_some_and(|it| it["type"] == "string");
        let other = if written && !several.is_empty() {
            Some(other)
        } else if written && item["oneOf"].is_array() {
            choices.push(("填写其他回答".into(), Value::Null));
            Some(other)
        } else {
            None
        };
        out.push(Field {
            key: key.clone(),
            prompt: if several.is_empty() {
                prompt
            } else {
                format!("{prompt}\n可以选几个，用顿号隔开：{}", several.join("、"))
            },
            choices,
            several,
            other,
        });
    }
    (!out.is_empty() && out.len() <= 8).then_some(out)
}

/// 弹一张提问卡并等主人回答；跳过或留空时返回 `None`。
#[async_trait]
pub(crate) trait Ask: Send + Sync {
    async fn ask(&self, title: &str, prompt: &str, choices: &[String]) -> Result<Option<String>>;
}

/// 请主人过目计划；计划全文已经在消息里。
async fn reviewPlan(source: &str, asker: &dyn Ask) -> Result<Option<Value>> {
    let title = format!("{source} 的计划");
    let approve = "按计划执行";
    let choices = [approve.to_owned(), "继续规划".to_owned()];
    let Some(answer) = asker.ask(&title, "计划写好了，要照它执行吗？", &choices).await? else {
        return Ok(None);
    };
    if answer == approve {
        return Ok(Some(json!({ "decision": "approve" })));
    }
    let feedback = asker.ask(&title, "想怎么改？", &[]).await?;
    Ok(Some(json!({ "decision": "revise", "feedback": feedback })))
}

/// 逐题问完整张表单。表单不受支持，或主人跳过任何一题，都返回 `None`。
pub(crate) async fn collect(request: &AcpElicitRequest, source: &str, asker: &dyn Ask) -> Result<Option<Value>> {
    if request.planId.is_some() {
        return reviewPlan(source, asker).await;
    }
    let Some(fields) = request.schema.as_ref().and_then(fields) else {
        return Ok(None);
    };
    let mut response = json!({});
    let count = fields.len();
    for (i, field) in fields.into_iter().enumerate() {
        let title = format!("{source} 提问 · {} / {count}", i + 1);
        let names: Vec<_> = field.choices.iter().map(|(name, _)| name.clone()).collect();
        let prompt = format!("{}\n请勿输入密码、凭据或验证码。", field.prompt);
        let Some(answer) = asker.ask(&title, &prompt, &names).await? else {
            return Ok(None);
        };
        if !field.several.is_empty() {
            let said = answer.split(['、', '，', ',', '\n']).map(str::trim).filter(|part| !part.is_empty());
            let (chosen, rest): (Vec<_>, Vec<_>) = said.partition(|part| field.several.iter().any(|name| name == part));
            response[field.key] = json!(chosen);
            if let (Some(other), false) = (field.other, rest.is_empty()) {
                response[other] = json!(rest.join("，"));
            }
            continue;
        }
        if names.is_empty() {
            response[field.key] = json!(answer);
            continue;
        }
        match field.choices.into_iter().find(|(name, _)| name == &answer) {
            Some((_, Value::Null)) if field.other.is_some() => {
                let Some(value) = asker.ask(&title, &prompt, &[]).await? else {
                    return Ok(None);
                };
                response[field.other.unwrap_or_default()] = json!(value);
            }
            Some((_, value)) => response[field.key] = value,
            None => return Ok(None),
        }
    }
    Ok(Some(response))
}
