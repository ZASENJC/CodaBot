import { supportsMode, referenceCounts, type ReferenceKind } from "@coda/canvas/video";
import type { VideoMode } from "@coda/providers/types";
import type { Kind, Model, VideoOptions } from "./types";

const mib = 1024 * 1024;
const totalReferenceLimit = 25 * mib;
export const referenceFormats = {
  image: ["image/png", "image/jpeg", "image/webp"],
  audio: ["audio/mpeg", "audio/mp3", "audio/mp4", "audio/x-m4a", "audio/aac", "audio/wav", "audio/x-wav", "audio/flac", "audio/ogg", "audio/opus"],
  video: ["video/mp4", "video/quicktime", "video/webm"],
};
export type { ReferenceKind };

export function referenceKind(type: string): ReferenceKind | undefined {
  if (referenceFormats.image.includes(type)) return "image";
  if (referenceFormats.audio.includes(type)) return "audio";
  if (referenceFormats.video.includes(type)) return "video";
}

// 导入时按最宽的上限检查，提交时再按用途检查。
export function referenceError(files: readonly Pick<Blob, "type" | "size">[], target: Kind = "picture") {
  const imageLimit = target === "picture" ? 20 : 8;
  if (files.length > 30) return "单次最多使用 30 份参考素材";
  let size = 0;
  for (const file of files) {
    const kind = referenceKind(file.type);
    if (!file.size || !kind) return "请选择支持的图片、音频或视频文件";
    if (kind === "image" && file.size > imageLimit * mib) return `单张参考图不能超过 ${imageLimit} MiB`;
    if (kind === "audio" && file.size > 20 * mib) return "单段参考音频不能超过 20 MiB";
    size += file.size;
  }
  if (size > totalReferenceLimit) return "参考素材合计不能超过 25 MiB";
}

export function videoOptions(model: Model, kinds: ReferenceKind[], preferred?: string) {
  const counts = referenceCounts(kinds);
  const choices = (model.options ?? []).filter(item => supportsMode(item.mode, counts));
  const names = new Map<string, VideoOptions["mode"]>();
  for (const item of choices) names.set(JSON.stringify(item.mode), item.mode);
  const mode = (preferred && names.get(preferred)) || choices[0]?.mode;
  const entries = choices.filter(item => JSON.stringify(item.mode) === JSON.stringify(mode));
  return { names, mode, entries };
}

export function pictureReferenceError({ references }: Model, kinds: ReferenceKind[]) {
  const { min, max } = references ?? { min: 0, max: 0 };
  if (kinds.some(kind => kind !== "image")) return "图片生成仅接受参考图";
  if (kinds.length < min) return "当前模型需要参考图";
  if (kinds.length > max) return max ? `当前模型最多使用 ${max} 张参考图` : "当前模型不支持参考图";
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
