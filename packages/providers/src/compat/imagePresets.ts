import presets from "./imagePresets.json";

// 图片模型的分辨率档位、比例和提交时对应的像素尺寸。按精确的上游模型 ID 登记，没登记的用最后一项。
// 桌面 Rust 端（crates/codaRuntime/src/media/imagePresets.rs）读同一份 JSON，数值依据见 docs/mediaCompatibilityLayer.md。
const table = presets as unknown as { models: string[]; sizes: Record<string, Record<string, string>> }[];

function sizesOf(modelId: string) {
  return (table.find(item => item.models.includes(modelId)) ?? table.at(-1)!).sizes;
}

export function imageOptions(modelId: string) {
  const sizes = sizesOf(modelId);
  return { imageSizes: Object.keys(sizes), imageRatios: Object.keys(Object.values(sizes)[0]!) };
}

// 把档位与比例换算成提交用的像素尺寸。只给比例时用最低一档，只给档位时按 1:1，表里没有的不换算。
export function imagePixels(modelId: string, size?: string, ratio?: string) {
  if (!size && !ratio) return;
  const sizes = sizesOf(modelId);
  return sizes[size ?? Object.keys(sizes)[0]!]?.[ratio ?? "1:1"];
}
