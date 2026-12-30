import { compareVideoResolutions } from "@coda/media/types";

export type ReferenceKind = "image" | "audio" | "video";
type Counts = Record<ReferenceKind, number>;
type Mode = string | string[];
type Mapping = { duration: number[]; resolution: string[]; modes?: string[] };

export function referenceCounts(kinds: readonly ReferenceKind[]): Counts {
  const counts = { image: 0, video: 0, audio: 0 };
  for (const kind of kinds) counts[kind]++;
  return counts;
}

export function supportsMode(mode: Mode, counts: Counts, maxReferences?: number) {
  const { image, video, audio } = counts;
  if (maxReferences !== undefined && image > maxReferences) return false;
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
  return (mode === "startFrameOptional" || mode === "endFrameOptional") && (image === 1 || image === 2);
}

export function videoRatios(ratios: string[], adaptiveRequiresInput: boolean | undefined, counts: Counts) {
  return adaptiveRequiresInput && !counts.image && !counts.video && !counts.audio
    ? ratios.filter(item => item !== "adaptive") : ratios;
}

export function modeEntries(model: { durationResolutionMap?: Mapping[] }, mode: string) {
  // 桌面宿主只按具体的字符串模式筛选。Web 的参考模式由网关目录提前展开。
  return (model.durationResolutionMap ?? []).filter(item =>
    !item.modes || item.modes.some(value => JSON.stringify(value) === mode));
}

export function videoDurations(entries: Mapping[]) {
  return [...new Set(entries.flatMap(item => item.duration))].sort((a, b) => a - b);
}

export function videoResolutions(entries: Mapping[], duration?: number, order: "catalog" | "size" = "size") {
  if (duration === undefined) return [];
  const sizes = [...new Set(entries.filter(item => item.duration.includes(duration)).flatMap(item => item.resolution))];
  return order === "catalog" ? sizes : sizes.sort(compareVideoResolutions);
}

export function defaultDuration(durations: number[], preferred?: number) {
  if (preferred !== undefined && durations.includes(preferred)) return preferred;
  return durations.includes(5) ? 5 : durations[0];
}

export function videoFrames<T>(mode: Mode | undefined, images: T[]) {
  if (!mode || Array.isArray(mode) || mode === "text") return { images };
  if (mode === "startFrameOptional" && images.length === 1) return { lastFrame: images[0] };
  return { firstFrame: images[0], lastFrame: mode === "singleImage" ? undefined : images[1] };
}
