import type { VideoMode } from "@coda/providers/types";
import type { Model, VideoOptions } from "./types";

const mib = 1024 * 1024;
const totalReferenceLimit = 25 * mib;
export const referenceFormats = {
  image: ["image/png", "image/jpeg", "image/webp"],
  audio: ["audio/mpeg", "audio/mp3", "audio/mp4", "audio/x-m4a", "audio/aac", "audio/wav", "audio/x-wav", "audio/flac", "audio/ogg", "audio/opus"],
  video: ["video/mp4", "video/quicktime", "video/webm"],
};
export type ReferenceKind = keyof typeof referenceFormats;

export function referenceKind(type: string): ReferenceKind | undefined {
  if (referenceFormats.image.includes(type)) return "image";
  if (referenceFormats.audio.includes(type)) return "audio";
  if (referenceFormats.video.includes(type)) return "video";
}

export function referenceError(files: readonly Blob[]) {
  if (files.length > 30) return "单次最多使用 30 份参考素材";
  let size = 0;
  for (const file of files) {
    const kind = referenceKind(file.type);
    if (!file.size || !kind) return "请选择支持的图片、音频或视频文件";
    if (kind === "image" && file.size > 8 * mib) return "单张参考图不能超过 8 MiB";
    if (kind === "audio" && file.size > 20 * mib) return "单段参考音频不能超过 20 MiB";
    size += file.size;
  }
  if (size > totalReferenceLimit) return "参考素材合计不能超过 25 MiB";
}

function supports(mode: VideoMode, counts: Record<ReferenceKind, number>) {
  const { image, video, audio } = counts;
  if (Array.isArray(mode)) {
    return image + video + audio > 0 && Object.entries(counts).every(([kind, count]) => {
      const limit = mode.find(item => item.startsWith(kind + "Reference:"));
      return count <= Number(limit?.split(":")[1] ?? 0);
    });
  }
  if (video || audio) return false;
  if (mode === "text") return image === 0;
  if (mode === "singleImage") return image === 1;
  if (mode === "startEndRequired") return image === 2;
  return image === 1 || image === 2;
}

export function videoOptions(model: Model, kinds: ReferenceKind[], preferred?: string) {
  const counts = { image: 0, video: 0, audio: 0 };
  for (const kind of kinds) counts[kind]++;
  const choices = (model.options ?? []).filter(item => supports(item.mode, counts));
  const names = new Map<string, VideoOptions["mode"]>();
  for (const item of choices) names.set(JSON.stringify(item.mode), item.mode);
  const mode = (preferred && names.get(preferred)) || choices[0]?.mode;
  const entries = choices.filter(item => JSON.stringify(item.mode) === JSON.stringify(mode));
  return { names, mode, entries };
}

export function musicReferenceError(model: Model, custom: boolean, kinds: ReferenceKind[]) {
  const caps = model.music;
  if (!caps) return "模型不支持音乐创作";
  if (kinds.length < caps.sources.min) return "当前模型需要参考音频";
  if (kinds.length === 0) return;
  if (kinds.some(kind => kind !== "audio")) return "音乐生成仅接受参考音频";
  if (!caps.sources.upload || caps.customOnly || caps.simpleMode === false) return "当前模型未开放参考音频";
  if (custom) return "参考音频仅适用于灵感模式";
  if (kinds.length > Math.min(5, caps.sources.max)) return "参考音频数量超出模型上限";
}
