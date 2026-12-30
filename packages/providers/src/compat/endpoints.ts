import { randomUUID } from "node:crypto";
import { z } from "zod";
import type { CompatAuthContext, CompatModelSpec, CompatMultipartBody, EndpointStyle, MediaInput, MediaVendorFamily, VideoRequest } from "./types";
import { findVideoChannelAdapter } from "./videoChannels";
import type { reasoningLevelsSchema } from "./catalog";

export type UpstreamCompatCatalogEntry =
  | { id: string; label: string; type: "text"; protocol: "openaiChatCompletions"; streaming: boolean; toolCalls: boolean; contextWindow?: number; maxOutputTokens: number; reasoningLevels?: z.infer<typeof reasoningLevelsSchema> }
  | (Omit<CompatModelSpec, "modelId" | "upstreamModelId" | "mode"> & { id: string; label: string; modes?: CompatModelSpec["mode"] });

export const fixedCanonicalPorts = {
  video: { submit: "/v1/video/generations", status: "/v1/video/generations/:taskId", artifacts: "/v1/video/generations/:taskId/artifacts", cancel: "/v1/video/generations/:taskId/cancel" },
  audio: { submit: "/v1/audio/generations", status: "/v1/audio/generations/:taskId", artifacts: "/v1/audio/generations/:taskId/artifacts", cancel: "/v1/audio/generations/:taskId/cancel" },
  image: { submit: "/v1/images/generations", edit: "/v1/images/edits" },
} as const;

export function resolveCompatBaseUrl(auth: CompatAuthContext): URL {
  const value = auth.mode === "custom" ? auth.baseUrl : auth.origin;
  let url: URL;
  try { url = new URL(value); } catch { throw new Error("站点媒体 Origin 无效"); }
  if (auth.mode === "custom") {
    if ((url.protocol !== "https:" && url.protocol !== "http:") || url.username || url.password || url.search || url.hash) {
      throw new Error("自定义媒体供应商地址无效");
    }
    const cleanPath = url.pathname.replace(/\/+$/, "").replace(/\/v1$/, "");
    url.pathname = cleanPath ? `${cleanPath}/` : "/";
    return url;
  }
  if ((url.protocol !== "https:" && !(url.protocol === "http:" && ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname))) || url.username || url.password || url.search || url.hash || url.pathname !== "/") {
    throw new Error("站点媒体 Origin 无效");
  }
  return url;
}

export function resolveModelVendor(modelId: string, type: "image" | "video" | "audio", protocol?: string, explicitVendor?: MediaVendorFamily): MediaVendorFamily {
  if (explicitVendor) return explicitVendor;
  if (type === "image") return "openaiImages";
  const name = modelId.toLowerCase();
  if (type === "video") {
    if (name.includes("seedance")) return "seedance";
    if (name.includes("hailuo") || name.includes("minimax")) return "hailuo";
    return "openaiVideo";
  }
  if (name.includes("seed-audio") || name.includes("seedaudio")) return "seedAudio";
  if (name.includes("lyria")) return "lyria";
  if (["music3", "minimax", "music-01", "music-2.0", "music-v3"].some(part => name.includes(part))) return "minimaxMusic";
  if (protocol === "newApiMusicAsync" || ["suno", "chirp", "music-"].some(part => name.includes(part))) return "suno";
  return "openaiSpeech";
}

type VideoPreset = {
  label: string;
  vendor?: MediaVendorFamily;
  endpointStyle?: EndpointStyle;
  modes?: unknown;
  durationResolutionMap?: { duration: number[]; resolution: string[]; modes?: string[] }[];
  ratio?: string[];
  audio?: boolean | "optional";
};

const defaultVideoRatios = ["16:9", "9:16", "1:1", "4:3", "3:4", "21:9"];
const adaptiveVideoRatios = [...defaultVideoRatios, "adaptive"];

const compatVideoPresets: Record<string, VideoPreset> = {
  "MiniMax-H3-768P": { label: "MiniMax-H3-768P", vendor: "hailuo", modes: ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional"], durationResolutionMap: [{ duration: [5, 10], resolution: ["768p"] }], ratio: [...defaultVideoRatios] },
  "MiniMax-H3-2K": { label: "MiniMax-H3-2K", vendor: "hailuo", modes: ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional"], durationResolutionMap: [{ duration: [5, 10], resolution: ["2K"] }], ratio: [...defaultVideoRatios] },
  "MiniMax-H3": { label: "MiniMax-H3", vendor: "hailuo", modes: ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional"], durationResolutionMap: [{ duration: [5, 10], resolution: ["768p", "2K"] }], ratio: [...defaultVideoRatios] },
  "seedance-2-0-pro-fast": { label: "Seedance 2.0 Pro Fast", vendor: "seedance", endpointStyle: "auto", modes: ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional", ["imageReference:9", "videoReference:3", "audioReference:3"]], durationResolutionMap: [{ duration: [5, 10], resolution: ["1080p"] }], ratio: [...adaptiveVideoRatios], audio: "optional" },
  "minimax-hailuo-video": { label: "海螺 Hailuo 视频", vendor: "hailuo", endpointStyle: "auto", modes: ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional"], durationResolutionMap: [{ duration: [6, 10], resolution: ["768p", "1080p"] }], ratio: [...defaultVideoRatios], audio: true },
  "kling-4.5-preview": { label: "kling-4.5-preview", endpointStyle: "auto", modes: ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional", ["imageReference:4"]], durationResolutionMap: [{ duration: Array.from({ length: 42 }, (_, i) => i + 4), resolution: ["480p", "1080p"] }], ratio: [...defaultVideoRatios], audio: "optional" },
  "kling-4.5-preview-draft": { label: "kling-4.5-preview-draft", endpointStyle: "auto", modes: ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional", ["imageReference:4"]], durationResolutionMap: [{ duration: Array.from({ length: 42 }, (_, i) => i + 4), resolution: ["480p"] }], ratio: [...defaultVideoRatios], audio: "optional" },
  "happywan": { label: "happywan", endpointStyle: "auto", modes: ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional", ["imageReference:4"]], durationResolutionMap: [{ duration: Array.from({ length: 42 }, (_, i) => i + 4), resolution: ["480p", "720p", "1080p"] }], ratio: [...defaultVideoRatios], audio: "optional" },
  "seedance-2.5": { label: "seedance-2.5", vendor: "seedance", endpointStyle: "auto", modes: ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional", ["imageReference:9", "videoReference:3", "audioReference:3"]], durationResolutionMap: [{ duration: Array.from({ length: 27 }, (_, i) => i + 4), resolution: ["480p", "720p", "1080p"] }], ratio: [...adaptiveVideoRatios], audio: "optional" },
  "pixverse-v7": { label: "pixverse-v7", endpointStyle: "auto", modes: ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional", ["imageReference:4"]], durationResolutionMap: [{ duration: [4, 5, 6, 8, 10, 15, 30, 60], resolution: ["480p", "720p", "1080p", "2k"] }], ratio: [...defaultVideoRatios], audio: "optional" },
  "wan3.0-video": { label: "wan3.0-video", endpointStyle: "auto", modes: ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional", ["imageReference:4"]], durationResolutionMap: [{ duration: Array.from({ length: 29 }, (_, i) => i + 2), resolution: ["480P", "720P", "1080P"] }], ratio: [...defaultVideoRatios], audio: "optional" },
  "minimaxH3": { label: "minimaxH3", vendor: "openaiVideo", endpointStyle: "auto", modes: ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional", ["imageReference:4"]], durationResolutionMap: [{ duration: Array.from({ length: 29 }, (_, i) => i + 2), resolution: [] }], ratio: [...defaultVideoRatios] },
};

export function hasCompatVideoPreset(modelId: string): boolean {
  return Object.hasOwn(compatVideoPresets, modelId.trim());
}

function knownVideoModel(id: string): boolean {
  return hasCompatVideoPreset(id) || !!findVideoChannelAdapter(id);
}

export function videoAdapterId(modelId: string, upstreamModelId?: string): string {
  if (upstreamModelId?.trim()) return upstreamModelId.trim();
  const id = modelId.trim();
  const at = id.lastIndexOf("@");
  if (knownVideoModel(id) || at < 1 || at === id.length - 1) return id;
  const prefix = id.slice(0, at).trim();
  const group = id.slice(at + 1);
  const legacy = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(group);
  return knownVideoModel(prefix) || legacy ? prefix : id;
}

const compatAudioLabels: Record<string, string> = {
  "music-v6-generate": "Suno V6",
  "music-v6mini-generate": "Suno V6 Mini",
  "music-v6wild-generate": "Suno V6 Wild",
  "music-v6-generate-3": "Suno V6 (SunoAPI)",
  "music-music3": "MiniMax Music 3",
  "music-music3-generate": "MiniMax Music 3 (歌曲)",
  "music-music3-instrumental": "MiniMax Music 3 (纯音乐)",
  "music-minimax": "MiniMax Music",
  "music-minimax-generate": "MiniMax Music (歌曲)",
  "music-minimax-instrumental": "MiniMax Music (纯音乐)",
  "music-lyria3pro-generate": "Lyria 3 Pro",
  "music-lyria3pro-generate-2": "Lyria 3 Pro",
  "music-lyria35-generate": "Lyria 3.5",
  "music-lyria35-generate-2": "Lyria 3.5",
};

// 向量（embedding）模型按名称识别：不进聊天模型列表，只供记忆检索选用；重排模型（rerank）不算。
// ACT: 上游 NewAPI 目录不区分向量模型，按名称判断；以后上游给出类型时改用上游字段。
export function isEmbeddingModelId(modelId: string) {
  const id = modelId.trim().toLowerCase();
  return !id.includes("rerank") && (/embed/.test(id) || /(^|[/_-])(bge|gte|e5)-/.test(id) || id.startsWith("voyage-"));
}

export function resolveUpstreamCompatModel(modelId: string, metadata?: { category?: string; group?: string; groups?: readonly string[]; vendor?: string }): UpstreamCompatCatalogEntry {
  const id = modelId.trim();
  const lower = id.toLowerCase();
  const category = [metadata?.category, metadata?.group, ...(metadata?.groups ?? [])].filter(Boolean).join(" ").toLowerCase();
  const explicitVideoMarker = ["video", "-t2v", "_t2v", "/t2v", "-i2v", "_i2v", "/i2v", "-r2v", "_r2v", "/r2v"].some(part => lower.includes(part));
  const explicitImageOnly = !explicitVideoMarker && ["image", "photon", "-t2i", "_t2i", "/t2i", "-i2i", "_i2i", "/i2i"].some(part => lower.includes(part));
  // 计费分组可能同时包含图片、视频与音乐，明确的图片模型名称优先于分组名称。
  const imageModel = explicitImageOnly || ["imagine", "banana", "dall", "flux", "ideogram", "recraft", "midjourney", "seedream", "imagen", "stable-diffusion", "novelai"].some(part => lower.includes(part)) || lower.startsWith("nai-") || lower.includes("/nai-");
  const videoId = videoAdapterId(id);
  const exactPreset = hasCompatVideoPreset(videoId) ? compatVideoPresets[videoId] : undefined;
  if (exactPreset) {
    return {
      id, type: "video", protocol: "newApiVideoAsync", ...exactPreset,
      vendor: exactPreset.vendor ?? resolveModelVendor(videoId, "video", "newApiVideoAsync"),
      strictResolutions: true, strictDurations: false, strictRatios: false,
    };
  }
  const channelAdapter = findVideoChannelAdapter(videoId);
  const channelModel = channelAdapter?.models[videoId];
  if (channelModel) {
    const { ratios, ...rest } = channelModel;
    return {
      id, type: "video", protocol: "newApiVideoAsync", ...rest,
      vendor: channelModel.vendor ?? resolveModelVendor(videoId, "video", "newApiVideoAsync"),
      ...(channelAdapter?.id === "video-botcf01" ? { adaptiveRequiresInput: true } : {}),
      ...(ratios ? { ratio: ratios } : {}),
      strictResolutions: true, strictDurations: true, strictRatios: true,
    };
  }
  if (lower.includes("seed-audio") || lower.includes("seedaudio")) {
    return { id, label: id === "seed-audio-1.0" ? "Seed Audio 1.0" : id, type: "audio", protocol: "openaiSpeech", vendor: "seedAudio", sampleRates: [8000, 16000, 22050, 24000, 32000, 44100, 48000] };
  }
  const inferAudioFromGroup = !imageModel && !explicitVideoMarker;
  if (lower.startsWith("music-") || ["suno", "chirp", "lyria"].some(part => lower.includes(part)) || (inferAudioFromGroup && category.includes("音乐"))) {
    const vendor = resolveModelVendor(id, "audio", "newApiMusicAsync");
    return { id, label: compatAudioLabels[id] ?? id, type: "audio", protocol: "newApiMusicAsync", vendor };
  }
  if (["tts", "speech", "audio", "whisper", "voice"].some(part => lower.includes(part)) || (inferAudioFromGroup && (category.includes("语音") || category.includes("音频")))) {
    const vendor = resolveModelVendor(id, "audio", "openaiSpeech");
    return { id, label: id, type: "audio", protocol: "openaiSpeech", vendor };
  }
  const videoFamily = ["seedance", "hailuo", "minimax-h3", "minimaxh3", "sora", "kling", "veo", "wan", "runway", "pika", "pixverse", "vidu", "luma", "cogvideo", "omni-1"].some(part => lower.includes(part));
  if (explicitVideoMarker || (!explicitImageOnly && videoFamily) || (!imageModel && category.includes("视频"))) {
    const vendor = resolveModelVendor(videoId, "video", "newApiVideoAsync");
    return {
      id, label: id, type: "video", protocol: "newApiVideoAsync", vendor, endpointStyle: "auto",
      modes: vendor === "seedance"
        ? ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional", ["imageReference:9", "videoReference:3", "audioReference:3"]]
        : ["text", "singleImage", "startFrameOptional", "startEndRequired", "endFrameOptional", ["imageReference:9"]],
      durationResolutionMap: [{ duration: [4, 5, 6, 8, 10, 15], resolution: ["480p", "720p", "1080p", "2K", "4K"] }],
      ratio: vendor === "seedance" ? [...adaptiveVideoRatios] : [...defaultVideoRatios],
      audio: "optional",
      strictDurations: false,
      strictResolutions: false,
      strictRatios: false,
    };
  }
  if (imageModel || category.includes("图片") || category.includes("图像") || category.includes("绘图") || category.includes("生图")) {
    return {
      id, label: id, type: "image", protocol: "openaiImages", vendor: "openaiImages",
      modes: ["text", "singleImage", "multiReference"],
      imageSizes: ["1024x1024", "1536x1024", "1024x1536"],
      imageRatios: ["1:1", "3:2", "2:3"],
    };
  }
  return { id, label: id, type: "text", protocol: "openaiChatCompletions", streaming: true, toolCalls: true, maxOutputTokens: 32768 };
}

export const taskIdSchema = z.string().min(1).max(256).refine(value => value === value.trim() && !/[\u0000-\u001f\u007f]/.test(value));

export function invalid(message: string, status = 400): never {
  throw Object.assign(new Error(message), { status });
}

export function malformed(message = "站点媒体服务响应无效"): never {
  return invalid(message, 502);
}

export function failure(message: string, status: number, extra?: Record<string, unknown>): Error & { status: number } {
  return Object.assign(new Error(message), { status, ...extra });
}

export function safeReason(value: string, apiKey?: string): string {
  return (apiKey ? value.replaceAll(apiKey, "") : value).replace(/[\u0000-\u001f\u007f-\u009f]/g, " ")
    .replace(/\bsk-[A-Za-z0-9_-]+\b/g, "").replace(/Bearer\s+\S+/gi, "")
    .replace(/https?:\/\/\S+/gi, "").replace(/\b[A-Za-z0-9]{32,}\b/g, "").trim().slice(0, 200);
}

// 跨源产物交给宿主的受控公网下载器，供应商请求仅用于同源文件。
export function isExternalAsset(url: string, origin?: string) {
  if (url.startsWith("/") || !origin) return false;
  const target = new URL(url);
  if (target.origin === origin) return false;
  if (target.protocol !== "https:") invalid("跨源媒体地址必须使用 HTTPS");
  return true;
}

export function isAllowedRelativeMediaPath(value: string): boolean {
  if (!value.startsWith("/") || value.startsWith("//") || Buffer.byteLength(value, "utf8") > 4096) return false;
  for (let index = 0; index < value.length; index++) {
    const code = value.charCodeAt(index);
    if (code <= 0x20 || code === 0x7f || code === 0x5c || code === 0x23) return false;
  }
  const queryIndex = value.indexOf("?");
  const pathname = queryIndex >= 0 ? value.slice(0, queryIndex) : value;
  if (pathname.split("/").some(segment => segment === "." || segment === "..")) return false;
  try {
    const parsed = new URL(value, "https://relative.invalid");
    return parsed.origin === "https://relative.invalid" && !parsed.hash;
  } catch {
    return false;
  }
}

export function resultUrl(value: unknown): string {
  if (typeof value !== "string") malformed("生成结果缺少下载地址");
  try {
    const url = new URL(value);
    if (!["https:", "http:"].includes(url.protocol) || url.username || url.password) malformed("生成结果下载地址无效");
    return url.href;
  } catch (error) {
    if ((error as { status?: number }).status) throw error;
    return malformed("生成结果下载地址无效");
  }
}

/** 通用视频素材 content 项：首帧、尾帧、参考图、参考视频与参考音频按角色排列。 */
export function videoContentItems(request: VideoRequest) {
  return [
    ...(request.firstFrame ? [{ type: "image_url", image_url: { url: mediaInputToDataOrUrl(request.firstFrame, "image") }, role: "first_frame" }] : []),
    ...(request.lastFrame ? [{ type: "image_url", image_url: { url: mediaInputToDataOrUrl(request.lastFrame, "image") }, role: "last_frame" }] : []),
    ...(request.images ?? []).map(image => ({ type: "image_url", image_url: { url: mediaInputToDataOrUrl(image, "image") }, role: "reference_image" })),
    ...(request.videos ?? []).map(video => ({ type: "video_url", video_url: { url: mediaInputToDataOrUrl(video, "video") }, role: "reference_video" })),
    ...(request.audios ?? []).map(audio => ({ type: "audio_url", audio_url: { url: mediaInputToDataOrUrl(audio, "audio") }, role: "reference_audio" })),
  ];
}

export function mediaInputToDataOrUrl(input: MediaInput, expectedType: "image" | "audio" | "video"): string {
  if (input.type === "url") {
    let url: URL;
    try { url = new URL(input.url); } catch { return invalid("参考素材地址无效"); }
    if (!["http:", "https:"].includes(url.protocol) || url.username || url.password) invalid("参考素材地址无效");
    return url.href;
  }
  if (!input.mimeType.startsWith(`${expectedType}/`)) invalid("参考素材类型无效");
  const data = input.type === "binary" ? Buffer.from(input.data).toString("base64") : input.data;
  return expectedType === "image" && data.startsWith("data:") ? data : `data:${input.mimeType};base64,${data}`;
}

function escapeMultipartToken(value: string): string {
  return value.replace(/[\r\n"]/g, "");
}

export function isCompatMultipartBody(value: unknown): value is CompatMultipartBody {
  return Boolean(
    value &&
    typeof value === "object" &&
    (value as CompatMultipartBody).kind === "multipart" &&
    typeof (value as CompatMultipartBody).contentType === "string" &&
    (value as CompatMultipartBody).bytes instanceof Uint8Array,
  );
}

export function encodeCompatMultipart(
  fields: readonly [string, string][],
  files: readonly { name: string; filename: string; contentType: string; bytes: Uint8Array }[],
): CompatMultipartBody {
  const boundary = `----codaFormBoundary${randomUUID().replaceAll("-", "")}`;
  const chunks: Buffer[] = [];
  for (const [name, value] of fields) {
    chunks.push(Buffer.from(
      `--${boundary}\r\nContent-Disposition: form-data; name="${escapeMultipartToken(name)}"\r\n\r\n${value}\r\n`,
      "utf8",
    ));
  }
  for (const file of files) {
    chunks.push(
      Buffer.from(
        `--${boundary}\r\nContent-Disposition: form-data; name="${escapeMultipartToken(file.name)}"; filename="${escapeMultipartToken(file.filename)}"\r\nContent-Type: ${escapeMultipartToken(file.contentType)}\r\n\r\n`,
        "utf8",
      ),
      Buffer.from(file.bytes.buffer, file.bytes.byteOffset, file.bytes.byteLength),
      Buffer.from("\r\n", "utf8"),
    );
  }
  chunks.push(Buffer.from(`--${boundary}--\r\n`, "utf8"));
  return {
    kind: "multipart",
    contentType: `multipart/form-data; boundary=${boundary}`,
    bytes: Buffer.concat(chunks),
  };
}
