//! 媒体生成请求入参校验、价格估算与厂商推断，
//! 对照 `packages/media/src/{validation,types}.ts` 与 `packages/providers/src/compat/endpoints.ts`。
#![allow(non_snake_case, non_upper_case_globals)]
use super::{
    musicCatalog::getDirectMusicCapabilities,
    videoChannels::{compatVideoPreset, findVideoChannelAdapter, resolveAdapterModelId},
};
use coda_core::offlineProviders::OfflineVideoCapabilities;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::sync::LazyLock;

pub const defaultVideoRatios: &[&str] = &["16:9", "9:16", "1:1", "4:3", "3:4", "21:9"];
pub const adaptiveVideoRatios: &[&str] = &[
    "16:9", "9:16", "1:1", "4:3", "3:4", "21:9", "adaptive",
];
pub const defaultVideoDurations: &[u32] = &[4, 5, 6, 8, 10, 15];
pub const defaultVideoResolutions: &[&str] = &["480p", "720p", "1080p", "2K", "4K"];

pub fn defaultVideoRatiosForVendor(vendor: &str) -> &'static [&'static str] {
    if vendor == "seedance" {
        adaptiveVideoRatios
    } else {
        defaultVideoRatios
    }
}

pub fn defaultVideoModes(vendor: &str) -> Value {
    if vendor == "seedance" {
        json!([
            "text",
            "singleImage",
            "startFrameOptional",
            "startEndRequired",
            "endFrameOptional",
            ["imageReference:9", "videoReference:3", "audioReference:3"]
        ])
    } else {
        json!([
            "text",
            "singleImage",
            "startFrameOptional",
            "startEndRequired",
            "endFrameOptional",
            ["imageReference:9"]
        ])
    }
}

pub fn isValidVideoRatio(ratio: &str) -> bool {
    ratio == "adaptive" || ratioPattern.is_match(ratio)
}

static ratioPattern: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[1-9]\d{0,3}:[1-9]\d{0,3}$").expect("static regex"));
static refModePattern: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(image|video|audio)Reference:(?:[1-9]\d?|1\d{2}|2[0-4]\d|25[0-6])$")
        .expect("static regex")
});
static imageMimePattern: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^image/[a-z0-9.+-]+$").expect("static regex"));
static videoMimePattern: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^video/[a-z0-9.+-]+$").expect("static regex"));
static audioMimePattern: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^audio/[a-z0-9.+-]+$").expect("static regex"));

pub fn isValidUuid(raw: &str) -> bool {
    let b = raw.as_bytes();
    if b.len() != 36 || b[8] != b'-' || b[13] != b'-' || b[18] != b'-' || b[23] != b'-' {
        return false;
    }
    if !b
        .iter()
        .enumerate()
        .all(|(i, &c)| matches!(i, 8 | 13 | 18 | 23) || c.is_ascii_hexdigit())
    {
        return false;
    }
    if raw.eq_ignore_ascii_case("00000000-0000-0000-0000-000000000000")
        || raw.eq_ignore_ascii_case("ffffffff-ffff-ffff-ffff-ffffffffffff")
    {
        return true;
    }
    (b'1'..=b'8').contains(&b[14]) && matches!(b[19], b'8' | b'9' | b'a' | b'b' | b'A' | b'B')
}

pub fn validateRelativePath(path: &str) -> Result<(), String> {
    let len = path.encode_utf16().count();
    if !(1..=2048).contains(&len) {
        return Err("路径必须是工作区内的相对路径，不能包含空路径段或 ..".into());
    }
    if path.starts_with(['/', '\\'])
        || path.contains(':')
        || path.chars().any(|c| (c as u32) <= 0x1f)
    {
        return Err("路径必须是工作区内的相对路径，不能包含空路径段或 ..".into());
    }
    if path
        .split(['/', '\\'])
        .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err("路径必须是工作区内的相对路径，不能包含空路径段或 ..".into());
    }
    Ok(())
}

fn validateMediaRef(value: &Value, mimePattern: &Regex, label: &str) -> Result<(), String> {
    let obj = value.as_object().ok_or_else(|| format!("{label} 格式无效"))?;
    if obj.len() != 2 || !obj.contains_key("path") || !obj.contains_key("mimeType") {
        return Err(format!("{label} 包含非法字段"));
    }
    let path = obj
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{label}.path 无效"))?;
    validateRelativePath(path)?;
    let mime = obj
        .get("mimeType")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{label}.mimeType 无效"))?;
    if !mimePattern.is_match(mime) {
        return Err(format!("{label}.mimeType 无效"));
    }
    Ok(())
}

fn validateMediaRefList(
    map: &Map<String, Value>,
    key: &str,
    mimePattern: &Regex,
) -> Result<(), String> {
    let Some(val) = map.get(key) else {
        return Ok(());
    };
    let arr = val
        .as_array()
        .ok_or_else(|| format!("字段 {key} 参数无效"))?;
    if arr.len() > 64 {
        return Err(format!("字段 {key} 参数无效"));
    }
    for item in arr {
        validateMediaRef(item, mimePattern, key)?;
    }
    Ok(())
}

fn checkTrimmed(map: &Map<String, Value>, key: &str, min: usize, max: usize) -> Result<String, String> {
    let raw = map
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("字段 {key} 参数无效"))?;
    let trimmed = raw.trim();
    let len = trimmed.encode_utf16().count();
    if !(min..=max).contains(&len) {
        return Err(format!("字段 {key} 参数无效"));
    }
    Ok(trimmed.to_owned())
}

fn checkOptionalTrimmed(
    map: &Map<String, Value>,
    key: &str,
    min: usize,
    max: usize,
) -> Result<Option<String>, String> {
    if !map.contains_key(key) {
        return Ok(None);
    }
    checkTrimmed(map, key, min, max).map(Some)
}

fn checkAllowedKeys(map: &Map<String, Value>, allowed: &[&str]) -> Result<(), String> {
    if let Some(unknown) = map.keys().find(|k| !allowed.contains(&k.as_str())) {
        return Err(format!("字段 {unknown} 参数无效"));
    }
    Ok(())
}

/// 校验并规范化媒体生成请求，返回规范化后的 JSON 对象（去首尾空白，与 Zod `trim()` 一致）。
/// `allowEmptyPrompt` 供 `/api/ai/media/price` 复用（允许空 prompt 估算价格）。
/// `allowOutputDirectory` 对 HTTP 路由为 true，对插件服务为 false（对齐 `omit({ outputDirectory: true })`）。
pub fn validateMediaGenerationRequest(
    mediaType: &str,
    raw: &Map<String, Value>,
    allowEmptyPrompt: bool,
    allowOutputDirectory: bool,
) -> Result<Map<String, Value>, String> {
    let mut out = raw.clone();
    let minPrompt = if allowEmptyPrompt { 0 } else { 1 };
    let modelId = checkTrimmed(raw, "modelId", 1, 256)?;
    let prompt = checkTrimmed(raw, "prompt", minPrompt, 100_000)?;
    out.insert("modelId".into(), Value::String(modelId));
    out.insert("prompt".into(), Value::String(prompt));

    if let Some(val) = raw.get("outputDirectory") {
        if !allowOutputDirectory {
            return Err("字段 outputDirectory 参数无效".into());
        }
        let s = val.as_str().ok_or("字段 outputDirectory 参数无效")?;
        validateRelativePath(s)?;
    }

    match mediaType {
        "image" => {
            checkAllowedKeys(
                raw,
                &[
                    "modelId",
                    "prompt",
                    "outputDirectory",
                    "images",
                    "ratio",
                    "mask",
                    "n",
                    "size",
                    "quality",
                    "outputFormat",
                ],
            )?;
            validateMediaRefList(raw, "images", &imageMimePattern)?;
            if let Some(mask) = raw.get("mask") {
                validateMediaRef(mask, &imageMimePattern, "mask")?;
            }
            if let Some(r) = raw.get("ratio") {
                let s = r.as_str().ok_or("字段 ratio 参数无效")?;
                if !ratioPattern.is_match(s) {
                    return Err("字段 ratio 参数无效".into());
                }
            }
            if let Some(n) = raw.get("n")
                && !n.as_i64().is_some_and(|v| (1..=16).contains(&v))
            {
                return Err("字段 n 参数无效".into());
            }
            for k in ["size", "quality", "outputFormat"] {
                if let Some(trimmed) = checkOptionalTrimmed(raw, k, 1, 64)? {
                    out.insert(k.into(), Value::String(trimmed));
                }
            }
        }
        "video" => {
            checkAllowedKeys(
                raw,
                &[
                    "modelId",
                    "prompt",
                    "outputDirectory",
                    "images",
                    "ratio",
                    "videos",
                    "audios",
                    "firstFrame",
                    "lastFrame",
                    "resolution",
                    "duration",
                    "generateAudio",
                    "mode",
                ],
            )?;
            validateMediaRefList(raw, "images", &imageMimePattern)?;
            validateMediaRefList(raw, "videos", &videoMimePattern)?;
            validateMediaRefList(raw, "audios", &audioMimePattern)?;
            if let Some(first) = raw.get("firstFrame") {
                validateMediaRef(first, &imageMimePattern, "firstFrame")?;
            }
            if let Some(last) = raw.get("lastFrame") {
                validateMediaRef(last, &imageMimePattern, "lastFrame")?;
            }
            if let Some(r) = raw.get("ratio") {
                let s = r.as_str().ok_or("字段 ratio 参数无效")?;
                if !isValidVideoRatio(s) {
                    return Err("字段 ratio 参数无效".into());
                }
            }
            if let Some(trimmed) = checkOptionalTrimmed(raw, "resolution", 1, 64)? {
                out.insert("resolution".into(), Value::String(trimmed));
            }
            if let Some(d) = raw.get("duration")
                && !d
                    .as_f64()
                    .is_some_and(|v| v.is_finite() && v > 0.0 && v <= 3600.0)
            {
                return Err("字段 duration 参数无效".into());
            }
            if let Some(g) = raw.get("generateAudio")
                && !g.is_boolean()
            {
                return Err("字段 generateAudio 参数无效".into());
            }
            if let Some(mode) = raw.get("mode") {
                match mode {
                    Value::String(s)
                        if matches!(
                            s.as_str(),
                            "singleImage"
                                | "startEndRequired"
                                | "endFrameOptional"
                                | "startFrameOptional"
                                | "text"
                        ) => {}
                    Value::Array(arr)
                        if (1..=3).contains(&arr.len())
                            && arr.iter().all(|v| {
                                v.as_str().is_some_and(|s| refModePattern.is_match(s))
                            }) => {}
                    _ => return Err("字段 mode 参数无效".into()),
                }
            }
        }
        "audio" => {
            checkAllowedKeys(
                raw,
                &[
                    "modelId",
                    "prompt",
                    "outputDirectory",
                    "images",
                    "audios",
                    "duration",
                    "voice",
                    "speed",
                    "volume",
                    "pitch",
                    "language",
                    "format",
                    "sampleRate",
                ],
            )?;
            validateMediaRefList(raw, "images", &imageMimePattern)?;
            validateMediaRefList(raw, "audios", &audioMimePattern)?;
            if let Some(d) = raw.get("duration")
                && !d
                    .as_f64()
                    .is_some_and(|v| v.is_finite() && v > 0.0 && v <= 3600.0)
            {
                return Err("字段 duration 参数无效".into());
            }
            if let Some(trimmed) = checkOptionalTrimmed(raw, "voice", 1, 256)? {
                out.insert("voice".into(), Value::String(trimmed));
            }
            if let Some(v) = raw.get("speed")
                && !v.as_f64().is_some_and(|n| n.is_finite() && n > 0.0)
            {
                return Err("字段 speed 参数无效".into());
            }
            for k in ["volume", "pitch"] {
                if let Some(v) = raw.get(k)
                    && !v.as_f64().is_some_and(f64::is_finite)
                {
                    return Err(format!("字段 {k} 参数无效"));
                }
            }
            for k in ["language", "format"] {
                if let Some(trimmed) = checkOptionalTrimmed(raw, k, 1, 64)? {
                    out.insert(k.into(), Value::String(trimmed));
                }
            }
            if let Some(v) = raw.get("sampleRate")
                && !v.as_i64().is_some_and(|n| n > 0)
            {
                return Err("字段 sampleRate 参数无效".into());
            }
        }
        _ => return Err("字段 mediaType 参数无效".into()),
    }
    Ok(out)
}

pub use crate::pricing::hasModelPrice as hasMediaModelPrice;
use crate::pricing::positiveNumber;

fn formatPriceNumber(value: f64) -> String {
    let rounded = (value * 1_000_000.0).round() / 1_000_000.0;
    let normalized = if rounded == 0.0 { 0.0 } else { rounded };
    let mut buf = ryu_js::Buffer::new();
    buf.format(normalized).to_owned()
}

fn readGroupRatio(pricing: &Map<String, Value>) -> f64 {
    positiveNumber(pricing.get("groupRatio")).unwrap_or(1.0)
}

fn formatUsageTerms(rate: &Value, price: impl Fn(f64) -> String) -> String {
    let mut parts = Vec::new();
    if let Some(base) = positiveNumber(rate.get("base")) {
        parts.push(price(base));
    }
    if let Some(perSecond) = positiveNumber(rate.get("perSecond")) {
        parts.push(format!("{}/秒", price(perSecond)));
    }
    if let Some(perRequest) = positiveNumber(rate.get("perRequest")) {
        parts.push(format!("{}/次", price(perRequest)));
    }
    parts.join(" + ")
}

fn estimateUsageCost(
    rates: &[Value],
    duration: Option<f64>,
    resolution: Option<&str>,
) -> Option<f64> {
    let matched = rates
        .iter()
        .find(|item| {
            item.get("resolution")
                .and_then(Value::as_str)
                .is_some_and(|r| Some(r) == resolution)
        })
        .or_else(|| {
            if rates
                .iter()
                .any(|item| item.get("resolution").and_then(Value::as_str).is_some())
                && resolution.is_none()
            {
                None
            } else {
                rates
                    .iter()
                    .find(|item| item.get("resolution").and_then(Value::as_str).is_none())
            }
        })?;
    let perSecond = positiveNumber(matched.get("perSecond"));
    if perSecond.is_some() && !duration.is_some_and(|d| d.is_finite() && d > 0.0) {
        return None;
    }
    let base = positiveNumber(matched.get("base")).unwrap_or(0.0);
    let perSecCost = perSecond.unwrap_or(0.0) * duration.unwrap_or(0.0).ceil();
    let perReq = positiveNumber(matched.get("perRequest")).unwrap_or(0.0);
    Some(base + perSecCost + perReq)
}

/// 对照 `packages/media/src/types.ts` 的 `estimateMediaPrice`。
pub fn estimateMediaPrice(
    pricing: Option<&Value>,
    duration: Option<f64>,
    resolution: Option<&str>,
) -> Value {
    if !hasMediaModelPrice(pricing) {
        return Value::Null;
    }
    let Some(pricing) = pricing.and_then(Value::as_object) else {
        return Value::Null;
    };
    let groupRatio = readGroupRatio(pricing);
    let currency = pricing
        .get("currency")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("积分");
    let groupTip = pricing
        .get("groupRatio")
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .map(|n| format!(" · 分组倍率 {}x", formatPriceNumber(n)))
        .unwrap_or_default();
    let isPerCall = pricing.get("quotaType").and_then(Value::as_i64) == Some(1);
    if isPerCall
        && let Some(usage) = pricing.get("usagePrices").and_then(Value::as_array)
    {
        let unit = if currency.is_ascii() {
            format!(" {currency}")
        } else {
            currency.to_owned()
        };
        let ratesText: Vec<String> = usage
            .iter()
            .map(|rate| {
                let tier = rate.get("tier").and_then(Value::as_str).unwrap_or("base");
                let prefix = if tier == "base" {
                    String::new()
                } else {
                    format!("{tier} ")
                };
                format!(
                    "{prefix}{}",
                    formatUsageTerms(rate, |v| format!("{}{unit}", formatPriceNumber(v)))
                )
            })
            .collect();
        let cost = estimateUsageCost(usage, duration, resolution);
        let price = match cost {
            Some(c) => format!("{} {currency}", formatPriceNumber(c * groupRatio)),
            None => "按时长与分辨率计价".to_owned(),
        };
        return json!({
            "price": price,
            "tips": format!("基础价 {}{groupTip}，按所选时长与分辨率扣费，实际费用以结算为准。", ratesText.join("；")),
        });
    }
    if isPerCall {
        let unitPrice = positiveNumber(pricing.get("callPrice")).unwrap_or(0.0);
        return json!({
            "price": format!("{} {currency}", formatPriceNumber(unitPrice * groupRatio)),
            "tips": format!("单次价格 {} {currency}{groupTip}，实际费用以结算为准。", formatPriceNumber(unitPrice)),
        });
    }
    let inputRate =
        positiveNumber(pricing.get("tokenPrices").and_then(|t| t.get("input"))).unwrap_or(0.0);
    let outputRate = pricing
        .get("tokenPrices")
        .and_then(|t| t.get("output"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    json!({
        "price": format!(
            "输入 {} / 输出 {} {currency} / 1M Token",
            formatPriceNumber(inputRate * groupRatio),
            formatPriceNumber(outputRate * groupRatio),
        ),
        "tips": format!(
            "按量计费，每 1M Token 基础价 输入 {} / 输出 {} {currency}{groupTip}，实际费用以结算为准。",
            formatPriceNumber(inputRate),
            formatPriceNumber(outputRate),
        ),
    })
}

/// 对照 `packages/providers/src/compat/endpoints.ts` 的 `resolveModelVendor`。
pub fn resolveModelVendor(
    modelId: &str,
    mediaType: &str,
    protocol: Option<&str>,
    explicitVendor: Option<&str>,
) -> &'static str {
    if let Some(v) = explicitVendor {
        match v {
            "seedance" => return "seedance",
            "hailuo" => return "hailuo",
            "openaiVideo" => return "openaiVideo",
            "suno" => return "suno",
            "minimaxMusic" => return "minimaxMusic",
            "lyria" => return "lyria",
            "seedAudio" => return "seedAudio",
            "openaiSpeech" => return "openaiSpeech",
            "openaiImages" => return "openaiImages",
            _ => {}
        }
    }
    if mediaType == "image" {
        return "openaiImages";
    }
    let name = modelId.to_ascii_lowercase();
    if mediaType == "video" {
        return if name.contains("seedance") {
            "seedance"
        } else if name.contains("hailuo") || name.contains("minimax") {
            "hailuo"
        } else {
            "openaiVideo"
        };
    }
    if name.contains("seed-audio") || name.contains("seedaudio") {
        return "seedAudio";
    }
    if name.contains("lyria") {
        return "lyria";
    }
    if ["music3", "minimax", "music-01", "music-2.0", "music-v3"]
        .iter()
        .any(|part| name.contains(part))
    {
        return "minimaxMusic";
    }
    if protocol == Some("newApiMusicAsync")
        || ["suno", "chirp", "music-"]
            .iter()
            .any(|part| name.contains(part))
    {
        return "suno";
    }
    "openaiSpeech"
}

pub(super) fn overrideDurationResolutionField(map: Value, field: &str, value: Value) -> Value {
    if let Value::Array(mut entries) = map
        && !entries.is_empty()
    {
        let mut updated = false;
        for entry in &mut entries {
            if let Some(obj) = entry.as_object_mut() {
                obj.insert(field.into(), value.clone());
                updated = true;
            }
        }
        if updated {
            return Value::Array(entries);
        }
    }
    let mut obj = Map::new();
    obj.insert(
        "duration".into(),
        if field == "duration" {
            value.clone()
        } else {
            json!(defaultVideoDurations)
        },
    );
    obj.insert(
        "resolution".into(),
        if field == "resolution" {
            value
        } else {
            json!(defaultVideoResolutions)
        },
    );
    Value::Array(vec![Value::Object(obj)])
}

pub(super) fn videoAudioValue(raw: &str) -> Value {
    match raw {
        "true" => json!(true),
        "false" => json!(false),
        _ => json!(raw),
    }
}

fn applyMaxReferenceImages(modes: Value, maxRef: u32, allowNewMode: bool) -> (Value, bool) {
    let Value::Array(items) = modes else {
        return (modes, true);
    };
    let mut out = Vec::with_capacity(items.len());
    let mut sawImageRef = false;
    for item in &items {
        match item {
            Value::String(mode) if maxRef == 0 && mode.as_str() != "text" => continue,
            Value::String(mode) if maxRef == 1 && mode.as_str() == "startEndRequired" => continue,
            Value::Array(tuple) => {
                let mut nextTuple = Vec::with_capacity(tuple.len());
                for elem in tuple {
                    if let Some(s) = elem.as_str()
                        && s.starts_with("imageReference:")
                    {
                        sawImageRef = true;
                        if maxRef > 0 {
                            nextTuple.push(json!(format!("imageReference:{maxRef}")));
                        }
                    } else {
                        nextTuple.push(elem.clone());
                    }
                }
                if !nextTuple.is_empty() {
                    out.push(Value::Array(nextTuple));
                }
            }
            other => out.push(other.clone()),
        }
    }
    if maxRef > 0 && !sawImageRef && allowNewMode {
        out.push(json!([format!("imageReference:{maxRef}")]));
    }
    if !allowNewMode && maxRef == 0 && out.is_empty() && !items.is_empty() {
        return (Value::Array(items), false);
    }
    (Value::Array(out), true)
}

/// 为自定义离线供应商中的媒体模型构建精确能力声明（接入视频渠道适配器、用户覆写与音乐档案，对齐 `providers.ts`）。
pub fn buildCustomMediaModelEntry(
    providerId: &str,
    providerName: &str,
    upstreamModelId: &str,
    label: &str,
    mediaType: &str,
    videoCaps: Option<&OfflineVideoCapabilities>,
) -> Value {
    let modelId = format!("custom:{providerId}:{upstreamModelId}");
    let displayLabel = if label.is_empty() {
        upstreamModelId
    } else {
        label
    };
    let mut entry = Map::new();
    entry.insert("providerLabel".into(), json!(providerName));
    entry.insert("customProviderId".into(), json!(providerId));
    entry.insert("category".into(), json!(providerName));
    entry.insert("modelId".into(), json!(modelId));
    entry.insert("label".into(), json!(displayLabel));
    entry.insert("type".into(), json!(mediaType));
    entry.insert("endpointStyle".into(), json!("auto"));

    match mediaType {
        "image" => {
            entry.insert("protocol".into(), json!("openaiImages"));
            entry.insert("vendor".into(), json!("openaiImages"));
            entry.insert("mode".into(), json!(["text", "singleImage", "multiReference"]));
            entry.insert(
                "imageSizes".into(),
                json!(["1024x1024", "1536x1024", "1024x1536"]),
            );
            entry.insert("imageRatios".into(), json!(["1:1", "3:2", "2:3"]));
        }
        "video" => {
            entry.insert("protocol".into(), json!("newApiVideoAsync"));
            let resolvedId = resolveAdapterModelId(upstreamModelId, None);
            let preset = compatVideoPreset(&resolvedId);
            let adapter = findVideoChannelAdapter(&resolvedId);
            let isChannelAdapter = adapter.is_some();
            let isFlow = adapter.as_ref().is_some_and(|a| a.kind == super::videoChannels::AdapterKind::Flow2Api);
            if adapter.as_ref().is_some_and(|a| a.kind == super::videoChannels::AdapterKind::Botcf) {
                entry.insert("adaptiveRequiresInput".into(), json!(true));
            }
            let spec = preset.or_else(|| adapter.map(|a| a.spec));
            let hasSpec = spec.is_some();
            let vendor = spec
                .as_ref()
                .and_then(|s| s.vendor)
                .unwrap_or_else(|| {
                    resolveModelVendor(&resolvedId, "video", Some("newApiVideoAsync"), None)
                });
            let mut modes = spec
                .as_ref()
                .map(|s| s.modes.clone())
                .unwrap_or_else(|| defaultVideoModes(vendor));
            let mut durResMap = spec
                .as_ref()
                .map(|s| s.durationResolutionMap.clone())
                .unwrap_or_else(|| {
                    json!([{
                        "duration": defaultVideoDurations,
                        "resolution": defaultVideoResolutions,
                    }])
                });
            let mut ratios = spec
                .as_ref()
                .and_then(|s| s.ratios.clone())
                .unwrap_or_else(|| json!(defaultVideoRatiosForVendor(vendor)));
            let mut audio = match &spec {
                Some(s) => s.audio,
                None => Some("optional"),
            };
            let mut strictDurations = isChannelAdapter;
            let mut strictResolutions = hasSpec;
            let mut strictRatios = isChannelAdapter;

            if let Some(caps) = videoCaps {
                if let Some(durs) = caps.durations.as_ref().filter(|v| !v.is_empty()) {
                    let intersected =
                        if isChannelAdapter && let Value::Array(entries) = &durResMap {
                            let allowedValues: Vec<Value> =
                                durs.iter().map(|d| json!(d)).collect();
                            let next: Vec<Value> = entries
                                .iter()
                                .filter_map(|entry| {
                                    let mut obj = entry.as_object()?.clone();
                                    let entryDurs = obj.get("duration").and_then(Value::as_array)?;
                                    let kept: Vec<Value> = entryDurs
                                        .iter()
                                        .filter(|val| {
                                            allowedValues.iter().any(|allowed| {
                                                match (val.as_f64(), allowed.as_f64()) {
                                                    (Some(a), Some(b)) => a == b,
                                                    _ => *val == allowed,
                                                }
                                            })
                                        })
                                        .cloned()
                                        .collect();
                                    if kept.is_empty() {
                                        return None;
                                    }
                                    obj.insert("duration".into(), Value::Array(kept));
                                    Some(Value::Object(obj))
                                })
                                .collect();
                            (!next.is_empty()).then_some(Value::Array(next))
                        } else {
                            None
                        };
                    durResMap = intersected.unwrap_or_else(|| {
                        overrideDurationResolutionField(durResMap, "duration", json!(durs))
                    });
                    strictDurations = true;
                }
                if let Some(resList) = caps.resolutions.as_ref().filter(|v| !isFlow && !v.is_empty()) {
                    durResMap =
                        overrideDurationResolutionField(durResMap, "resolution", json!(resList));
                    strictResolutions = true;
                }
                if let Some(ratioList) = caps.ratios.as_ref().filter(|v| !v.is_empty()) {
                    ratios = json!(ratioList);
                    strictRatios = true;
                }
                if let Some(maxRef) = caps.maxReferenceImages {
                    let (nextModes, applied) =
                        applyMaxReferenceImages(modes, maxRef, !isChannelAdapter);
                    modes = nextModes;
                    if applied {
                        entry.insert("maxReferences".into(), json!(maxRef));
                    }
                }
                if !isFlow && let Some(a) = caps.audio.as_deref() {
                    audio = Some(a);
                }
            }

            entry.insert("vendor".into(), json!(vendor));
            entry.insert("mode".into(), modes);
            entry.insert("durationResolutionMap".into(), durResMap);
            entry.insert("ratio".into(), ratios);
            if let Some(a) = audio {
                entry.insert("audio".into(), videoAudioValue(a));
            }
            entry.insert("strictDurations".into(), json!(strictDurations));
            entry.insert("strictResolutions".into(), json!(strictResolutions));
            entry.insert("strictRatios".into(), json!(strictRatios));
        }
        "audio" => {
            let lower = upstreamModelId.to_ascii_lowercase();
            if lower.contains("seed-audio") || lower.contains("seedaudio") {
                entry.insert("protocol".into(), json!("openaiSpeech"));
                entry.insert("vendor".into(), json!("seedAudio"));
                entry.insert(
                    "sampleRates".into(),
                    json!([8000, 16000, 22050, 24000, 32000, 44100, 48000]),
                );
            } else if let Some(mut music) = getDirectMusicCapabilities(upstreamModelId, None, false) {
                let vendor =
                    resolveModelVendor(upstreamModelId, "audio", Some("newApiMusicAsync"), None);
                entry.insert("protocol".into(), json!("newApiMusicAsync"));
                entry.insert("vendor".into(), json!(vendor));
                if let Some(obj) = music.as_object_mut() {
                    obj.insert("modelId".into(), json!(modelId));
                }
                entry.insert("music".into(), music);
            } else if lower.starts_with("music-")
                || ["suno", "chirp", "lyria"].iter().any(|p| lower.contains(p))
            {
                let vendor =
                    resolveModelVendor(upstreamModelId, "audio", Some("newApiMusicAsync"), None);
                entry.insert("protocol".into(), json!("newApiMusicAsync"));
                entry.insert("vendor".into(), json!(vendor));
            } else {
                entry.insert("protocol".into(), json!("openaiSpeech"));
                entry.insert("vendor".into(), json!("openaiSpeech"));
            }
        }
        _ => {}
    }
    Value::Object(entry)
}
