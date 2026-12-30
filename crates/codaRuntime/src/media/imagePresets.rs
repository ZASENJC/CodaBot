//! 图片模型的分辨率档位、比例和提交时对应的像素尺寸。按精确的上游模型 ID 登记，没登记的用最后一项。
//! 与 TypeScript 端（`packages/providers/src/compat/imagePresets.ts`）读同一份 JSON，数值依据见 `docs/mediaCompatibilityLayer.md`。
use super::{tasks::parseCustomModelKey, videoChannels::resolveAdapterModelId};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::sync::LazyLock;

#[derive(Deserialize)]
struct Preset {
    models: Vec<String>,
    // 档位 → 比例 → 像素尺寸，顺序即界面上的顺序。
    sizes: Map<String, Value>,
}

static presets: LazyLock<Vec<Preset>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(
        "../../../../packages/providers/src/compat/imagePresets.json"
    ))
    .expect("内置图片尺寸表无效")
});

fn sizesOf(modelId: &str) -> &'static Map<String, Value> {
    let listed = presets
        .iter()
        .find(|item| item.models.iter().any(|id| id == modelId));
    &listed.or(presets.last()).expect("内置图片尺寸表为空").sizes
}

// 目录条目的 modelId 可能带供应商或分组，登记表只认上游 ID。
fn modelSizes(model: &Value) -> &'static Map<String, Value> {
    let id = model["modelId"].as_str().unwrap_or_default();
    sizesOf(&match parseCustomModelKey(id) {
        Some((_, upstream)) => resolveAdapterModelId(&upstream, None),
        None => resolveAdapterModelId(id, model["upstreamModelId"].as_str()),
    })
}

/// 模型可选的分辨率档位与比例。
pub fn imageOptions(modelId: &str) -> (Vec<&'static str>, Vec<&'static str>) {
    let sizes = sizesOf(modelId);
    let ratios = sizes.values().next().and_then(Value::as_object);
    (
        sizes.keys().map(String::as_str).collect(),
        ratios
            .into_iter()
            .flat_map(Map::keys)
            .map(String::as_str)
            .collect(),
    )
}

/// 把档位与比例换算成提交用的像素尺寸。只给比例时用最低一档，只给档位时按 1:1，表里没有的不换算。
pub fn imagePixels(model: &Value, size: Option<&str>, ratio: Option<&str>) -> Option<&'static str> {
    let sizes = modelSizes(model);
    let tier = match size {
        Some(size) => sizes.get(size),
        None => ratio.and(sizes.values().next()),
    };
    tier?.get(ratio.unwrap_or("1:1"))?.as_str()
}

/// 像素尺寸对应的档位与比例。代理和旧的自动任务会直接写 1536x1024 这样的尺寸。
pub fn imageTier(model: &Value, pixels: &str) -> Option<(&'static str, &'static str)> {
    modelSizes(model).iter().find_map(|(tier, ratios)| {
        let (ratio, _) = ratios
            .as_object()?
            .iter()
            .find(|(_, value)| value.as_str() == Some(pixels))?;
        Some((tier.as_str(), ratio.as_str()))
    })
}

/// 宽高比与像素尺寸相同的比例，用于表里没有的尺寸。
pub fn imageShape(model: &Value, pixels: &str) -> Option<&'static str> {
    let shape = |text: &str, mark: char| {
        let (width, height) = text.split_once(mark)?;
        Some(width.parse::<f64>().ok()? / height.parse::<f64>().ok()?)
    };
    let target = shape(pixels, 'x')?;
    let ratios = modelSizes(model).values().next()?.as_object()?;
    ratios
        .keys()
        .map(String::as_str)
        .find(|ratio| shape(ratio, ':').is_some_and(|value| (value / target - 1.0).abs() < 0.01))
}
