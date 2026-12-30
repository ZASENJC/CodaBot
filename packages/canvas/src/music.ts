import { musicOperations } from "@coda/music/operations";
import type { MusicDraft, MusicModelCapabilities, MusicOperation } from "@coda/music/types";

export const musicFields: { key: string; label: string; kind: "text" | "boolean" | "number" | "gender" | "key" | "stem"; min?: number; max?: number; step?: number }[] = [
  { key: "prompt", label: "提示词", kind: "text" }, { key: "title", label: "标题", kind: "text" },
  { key: "style", label: "风格", kind: "text" }, { key: "lyrics", label: "歌词", kind: "text" },
  { key: "fullLyrics", label: "完整歌词", kind: "text" }, { key: "negativeTags", label: "排除风格", kind: "text" },
  { key: "instrumental", label: "纯音乐", kind: "boolean" }, { key: "backgroundMusic", label: "背景音乐", kind: "boolean" },
  { key: "soundLoop", label: "循环", kind: "boolean" }, { key: "grabLyrics", label: "提取歌词", kind: "boolean" },
  { key: "vocalGender", label: "人声", kind: "gender" }, { key: "soundKey", label: "调性", kind: "key" },
  { key: "stemName", label: "分轨", kind: "stem" }, { key: "soundTempo", label: "节奏", kind: "number", min: 1, max: 300 },
  { key: "styleWeight", label: "风格权重", kind: "number", min: 0, max: 1, step: 0.01 },
  { key: "weirdnessConstraint", label: "变化程度", kind: "number", min: 0, max: 1, step: 0.01 },
  { key: "audioWeight", label: "音频权重", kind: "number", min: 0, max: 1, step: 0.01 },
  { key: "duration", label: "时长（秒）", kind: "number", min: 1, max: 360 },
  { key: "variety", label: "多样性", kind: "number", min: 0, max: 4 },
  { key: "continueAt", label: "续写起点（秒）", kind: "number", min: 0, step: 0.1 },
  { key: "infillStartS", label: "片段起点（秒）", kind: "number", min: 0, step: 0.01 },
  { key: "infillEndS", label: "片段终点（秒）", kind: "number", min: 0, step: 0.01 },
];

export function visibleMusicFields(music: MusicModelCapabilities | undefined, op: MusicOperation,
  mode: MusicDraft["mode"], instrumental?: boolean) {
  const spec = musicOperations.find(item => item.op === op)!;
  const allowed: readonly string[] = [...spec.required, ...spec.optional];
  const richSimpleGenerate = op === "generate" && mode === "simple" && (music?.sources.max ?? 0) > 0;
  const simpleSpeech = op === "speech" && mode === "simple";
  return musicFields.filter(field => allowed.includes(field.key) && music?.supportedParams.includes(field.key)
    && !(richSimpleGenerate && !["prompt", "style", "lyrics", "instrumental"].includes(field.key))
    && !(op === "generate" && !richSimpleGenerate && (mode === "simple" ? !["prompt", "instrumental", "vocalGender", "soundTempo", "duration"].includes(field.key) : field.key === "prompt"))
    && !(simpleSpeech && ["style", "lyrics", "variety", "vocalGender", "backgroundMusic"].includes(field.key))
    && !(instrumental && (op === "generate" ? ["lyrics", "vocalGender", "audioWeight"] : ["lyrics", "vocalGender"]).includes(field.key))
    && !(music?.customOnly && ["negativeTags", "vocalGender", "styleWeight", "weirdnessConstraint", "audioWeight", "variety"].includes(field.key))
    && !(field.key === "grabLyrics" && !music?.grabLyrics));
}

// 浏览器只提交歌曲创作接口允许的字段，带音源的灵感模式将输入作为风格提交。
export function songFields(music: MusicModelCapabilities | undefined, custom: boolean, instrumental?: boolean) {
  const simple = !custom;
  const allowed = new Set(simple ? ["prompt", "instrumental", "duration"]
    : ["title", "style", "lyrics", "negativeTags", "instrumental", "vocalGender", "duration"]);
  const fields = music ? visibleMusicFields(music, "generate", simple ? "simple" : "custom", instrumental || music.instrumentalOnly)
    : musicFields.filter(field => !["negativeTags", "vocalGender", "duration"].includes(field.key)
      && !(instrumental && field.key === "lyrics"));
  const selected = fields.filter(field => allowed.has(field.key));
  if (simple && !selected.some(field => field.key === "prompt")) selected.push(musicFields[0]);
  return selected;
}
