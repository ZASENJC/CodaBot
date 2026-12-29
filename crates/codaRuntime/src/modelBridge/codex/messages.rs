//! Claude Code 的 Messages 请求复用宿主模型绑定、工具映射与重试，事件在编码 SSE 前转换。
use bytes::Bytes;
use serde_json::{Value, json};

fn blocks(value: &Value) -> Vec<Value> {
    if let Some(text) = value.as_str() {
        return vec![json!({"type":"input_text","text":text})];
    }
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| match b["type"].as_str() {
            Some("text") => Some(json!({"type":"input_text","text":b["text"]})),
            Some("image") => {
                let source = &b["source"];
                let url = format!(
                    "data:{};base64,{}",
                    source["media_type"].as_str()?,
                    source["data"].as_str()?
                );
                Some(json!({"type":"input_image","image_url":url}))
            }
            Some("tool_reference") => Some(json!({"type":"input_text","text":b["tool_name"]})),
            _ => None,
        })
        .collect()
}

pub(super) fn convert(body: &Value) -> Result<Value, &'static str> {
    if body["stream"] != true {
        return Err("Claude Code 模型桥仅接受流式请求");
    }
    let mut input = Vec::new();
    let system = blocks(&body["system"]);
    if !system.is_empty() {
        input.push(json!({"role":"system","content":system}));
    }
    for message in body["messages"].as_array().ok_or("缺少 messages")? {
        let role = &message["role"];
        let content = &message["content"];
        if content.is_string() {
            input.push(message.clone());
            continue;
        }
        let mut parts = vec![];
        let flush = |parts: &mut Vec<Value>, input: &mut Vec<Value>| {
            if !parts.is_empty() {
                input.push(json!({"role":role,"content":std::mem::take(parts)}))
            }
        };
        for b in content.as_array().ok_or("无效的消息内容")? {
            match b["type"].as_str() {
                Some("tool_use") => {
                    flush(&mut parts, &mut input);
                    input.push(json!({"type":"function_call","call_id":b["id"],"name":b["name"],"arguments":b["input"].to_string()}))
                }
                Some("tool_result") => {
                    flush(&mut parts, &mut input);
                    input.push(json!({"type":"function_call_output","call_id":b["tool_use_id"],"output":blocks(&b["content"]),"is_error":b["is_error"]}))
                }
                Some("thinking" | "redacted_thinking") => {}
                _ => parts.extend(blocks(&json!([b]))),
            }
        }
        flush(&mut parts, &mut input)
    }
    let tools=body["tools"].as_array().into_iter().flatten().filter(|t|t["input_schema"].is_object()).map(|t|json!({"type":"function","name":t["name"],"parameters":t["input_schema"],"description":t["description"]})).collect::<Vec<_>>();
    Ok(
        json!({"model":body["model"],"input":input,"tools":tools,"max_output_tokens":body["max_tokens"],"reasoning":{"effort":body["output_config"]["effort"]},"prompt_cache_key":body["metadata"]["user_id"].as_str().and_then(|s|serde_json::from_str::<Value>(s).ok()).map(|m|m["session_id"].clone())}),
    )
}

fn frame(value: Value) -> Bytes {
    Bytes::from(format!(
        "event: {}\ndata: {value}\n\n",
        value["type"].as_str().unwrap_or_default()
    ))
}
pub(super) fn error(message: &str) -> Bytes {
    frame(json!({"type":"error","error":{"type":"api_error","message":message}}))
}
#[derive(Default)]
pub(super) struct Writer {
    tools: bool,
}
impl Writer {
    pub(super) fn event(&mut self, event: &str, p: &Value) -> Bytes {
        let r = &p["response"];
        let index = &p["output_index"];
        let item = &p["item"];
        match event {
            "response.created" => frame(
                json!({"type":"message_start","message":{"type":"message","id":r["id"],"role":"assistant","content":[],"model":r["model"],"stop_reason":null,"stop_sequence":null,"usage":{"input_tokens":0,"output_tokens":0}}}),
            ),
            "response.output_item.added" => {
                let block = match item["type"].as_str() {
                    Some("function_call") => {
                        self.tools = true;
                        json!({"type":"tool_use","name":item["name"],"id":item["call_id"],"input":{}})
                    }
                    Some("reasoning") => json!({"type":"thinking","thinking":""}),
                    _ => json!({"type":"text","text":""}),
                };
                frame(json!({"type":"content_block_start","index":index,"content_block":block}))
            }
            "response.output_text.delta"
            | "response.function_call_arguments.delta"
            | "response.reasoning_summary_text.delta" => {
                let d = &p["delta"];
                let delta = match event {
                    "response.output_text.delta" => json!({"type":"text_delta","text":d}),
                    "response.function_call_arguments.delta" => {
                        json!({"type":"input_json_delta","partial_json":d})
                    }
                    _ => json!({"type":"thinking_delta","thinking":d}),
                };
                frame(json!({"type":"content_block_delta","index":index,"delta":delta}))
            }
            "response.output_item.done" => {
                frame(json!({"type":"content_block_stop","index":index}))
            }
            "response.completed" | "response.incomplete" => {
                let reason = if event == "response.incomplete" {
                    "max_tokens"
                } else if self.tools {
                    "tool_use"
                } else {
                    "end_turn"
                };
                let u = &r["usage"];
                let delta = frame(
                    json!({"type":"message_delta","delta":{"stop_reason":reason,"stop_sequence":null},"usage":{"input_tokens":u["input_tokens"].as_u64().unwrap_or_default(),"output_tokens":u["output_tokens"].as_u64().unwrap_or_default()}}),
                );
                Bytes::from([delta, frame(json!({"type":"message_stop"}))].concat())
            }
            "response.failed" => error(r["error"]["message"].as_str().unwrap_or("模型请求失败")),
            _ => Bytes::new(),
        }
    }
}
