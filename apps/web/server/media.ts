import { randomUUID } from "node:crypto";
import { z } from "zod";
import type { Response } from "express";
import { pipeline } from "node:stream/promises";
import { createSafeOutboundFetch } from "@coda/identity/oidc";
import { detectMimeType, isSupportedMediaMime, maxMediaSize } from "@coda/media/assets";
import type { MusicSource } from "@coda/music/types";
import { buildMusicInput } from "@coda/music/validation";
import type { ImageRequest, MediaAsset, MediaInput, VideoRequest, MusicResult, MusicRequest } from "@coda/providers/types";
import { createNewApiMediaProvider, validateNewApiMediaRequest, type NewApiMediaModel } from "@coda/providers/media/newApi";
import { safeReason } from "@coda/providers/compat";
import { access, gateway, reject, type Session } from "./auth";
import { catalog, fetchGateway, fetchPicture, query, type Choice } from "./catalog";
import { uploadAudio, type Reference } from "./references";
import { videoFrames } from "@coda/canvas/video";
import { videoOptions, musicReferenceError, pictureReferenceError, type ReferenceKind } from "../src/references";
import type { Task, Submission, Kind } from "../src/types";

export const submission = {
  requestId: z.uuid(),
  kind: z.enum(["music", "video", "picture"]),
  params: z.strictObject({
    modelId: z.string().min(1).max(256), prompt: z.string().max(16000),
    custom: z.boolean().optional(), instrumental: z.boolean().optional(),
    title: z.string().max(256).optional(), style: z.string().max(4000).optional(),
    lyrics: z.string().max(16000).optional(), variantId: z.string().max(128).optional(),
    videoMode: z.string().max(256).optional(),
    negativeTags: z.string().max(1000).optional(), vocalGender: z.enum(["m", "f"]).optional(),
    duration: z.number().int().positive().max(3600).optional(),
    resolution: z.string().max(32).optional(), ratio: z.string().max(16).optional(),
    size: z.string().max(64).optional(),
    generateAudio: z.boolean().optional(),
  }),
  images: z.array(z.string().max(12 * 1024 * 1024)).max(30).optional(),
};

function reference(value: string): MediaInput {
  const match = /^data:(image\/(?:png|jpeg|webp));base64,([A-Za-z0-9+/]+={0,2})$/.exec(value);
  if (!match) reject(400, "仅支持 PNG、JPEG 和 WebP 参考图");
  const [, mimeType, data] = match;
  if (data.length > 4 * Math.ceil(8 * 1024 * 1024 / 3)) reject(413, "参考图片过大");
  if (detectMimeType(Buffer.from(data.slice(0, 32), "base64"), "") !== mimeType) reject(400, "参考图格式无效");
  return { type: "base64", mimeType, data };
}

function videoRequest({ params, images = [] }: Submission, choice: Choice, files: Reference[]): VideoRequest {
  const { modelId, prompt, ratio, resolution, duration, generateAudio, videoMode } = params;
  const kinds: ReferenceKind[] = [...images.map(() => "image" as const), ...files.map(file => file.kind)];
  const { mode } = videoOptions(choice.view, kinds, videoMode);
  if (!mode || (videoMode && JSON.stringify(mode) !== videoMode)) reject(400, "参考素材与所选视频模式不匹配");
  const request: VideoRequest = { model: modelId, prompt, mode, ratio, resolution, duration, generateAudio };
  if (mode === "text") return request;
  const frames = [...images.map(reference), ...files.filter(file => file.kind === "image")];
  if (Array.isArray(mode)) {
    return {
      ...request, images: frames,
      videos: files.filter(file => file.kind === "video"),
      audios: files.filter(file => file.kind === "audio"),
    };
  }
  return { ...request, ...videoFrames(mode, frames) };
}

function pictureRequest({ params, images = [] }: Submission, choice: Choice, files: Reference[]): ImageRequest {
  const { modelId, prompt, size, ratio } = params;
  const inputs = [...images.map(reference), ...files];
  const error = pictureReferenceError(choice.view, [...images.map(() => "image" as const), ...files.map(file => file.kind)]);
  if (error) reject(400, error);
  return { model: modelId, prompt, size, ratio, images: inputs };
}

function musicRequest({ params, requestId }: Submission, model: NewApiMediaModel, sources?: MusicSource[]) {
  const music = model.music;
  if (!music) reject(400, "所选模型不支持音乐创作");
  const { modelId, prompt, style, title, lyrics, instrumental, custom, variantId } = params;
  const mode = custom || music.customOnly || music.simpleMode === false ? "custom" : "simple";
  try {
    const { negativeTags, vocalGender, duration } = params;
    const input = buildMusicInput({
      op: "generate", modelId, mode, variantId, instrumental, sources, duration,
      ...(mode === "custom" ? { title, style, lyrics, negativeTags, vocalGender }
        : music.sources.max > 0 ? { style: prompt } : { prompt }),
    }, music);
    return { input, requestId };
  } catch (cause) {
    const detail = cause instanceof z.ZodError ? cause.issues[0]?.message : (cause as Error).message;
    reject(400, safeReason(detail || "请核对音乐参数"));
  }
}

type Job = {
  kind: Kind;
  task: Task;
  taskId?: string;
  assets?: MediaAsset[];
  // 图片占用的内存。
  held: number;
  updated: number;
};
const queues = new WeakMap<Session, Map<string, Job>>();
const keepTime = 15 * 60000;
const mediaTypes = { music: "audio", video: "video", picture: "image" } as const;

// 网关不保存图片，内容只在生成响应里出现一次，先放在内存里等网页取走，保留到任务过期。
// 单个会话和全站各有上限，生成中的任务先按 16 MiB 预占，拿到结果后按实际大小计。
const reservedBytes = 16 * 1024 * 1024;
const sessionLimit = 128 * 1024 * 1024;
const totalLimit = 512 * 1024 * 1024;
const lostPicture = "这次的图片没有取回，网关不保存图片。请核对用量后重新生成";
let heldBytes = 0;
const taken = new Set<Job>();

function hold(job: Job, size: number) {
  heldBytes += size - job.held;
  job.held = size;
}

function dropImages(job: Job) {
  hold(job, 0);
  taken.delete(job);
  job.assets = [];
  job.task = { requestId: job.task.requestId, state: "failed", message: lostPicture };
}

// 内存不够时，从最早被网页取走的图片开始释放。
function reserve(jobs: Map<string, Job>) {
  const own = new Set(jobs.values());
  const ownFull = () => [...own].reduce((sum, job) => sum + job.held, reservedBytes) > sessionLimit;
  const full = () => heldBytes + reservedBytes > totalLimit;
  for (const job of taken) if (full() || (own.has(job) && ownFull())) dropImages(job);
  if (ownFull()) reject(429, "图片任务较多，请等前面的完成后再试");
  if (full()) reject(429, "使用的人较多，请稍后再试");
}

function holdImages(job: Job, assets: MediaAsset[]) {
  let size = 0;
  const images = assets.map((asset): MediaAsset => {
    if (asset.type !== "base64") return asset;
    const data = Buffer.from(asset.data, "base64");
    const mimeType = detectMimeType(data, "");
    if (!isSupportedMediaMime(mimeType, "image")) reject(502, "图片格式无效");
    size += data.length;
    return { type: "binary", mediaType: "image", mimeType, data };
  });
  hold(job, size);
  setTimeout(() => dropImages(job), keepTime).unref();
  return images;
}

function queue(session: Session) {
  let jobs = queues.get(session);
  if (!jobs) {
    jobs = new Map();
    queues.set(session, jobs);
  }
  for (const [id, job] of jobs) {
    if (job.task.state !== "running" && Date.now() - job.updated > keepTime) jobs.delete(id);
  }
  return jobs;
}

function start(session: Session, requestId: string, kind: Kind) {
  const jobs = queue(session);
  if (jobs.size >= 256 || [...jobs.values()].filter(item => item.task.state === "running").length >= 16) {
    reject(429, "任务较多，请稍后再试");
  }
  const job: Job = { kind, task: { requestId, state: "running" }, held: 0, updated: Date.now() };
  jobs.set(requestId, job);
  return job;
}

function provider(session: Session, job: Job, model: NewApiMediaModel) {
  const send: typeof fetch = Object.assign(async (input: Parameters<typeof fetch>[0], init?: RequestInit) => {
    const url = new URL(input instanceof Request ? input.url : String(input));
    const response = await (job.kind === "picture" ? fetchPicture : fetchGateway)(url, init);
    if (response.status === 401) session.lifetime.abort();
    return response;
  }, { preconnect: fetch.preconnect });
  return createNewApiMediaProvider({
    origin: gateway, model, gateway: true, requestId: job.task.requestId,
    fetchRequest: send, signal: session.lifetime.signal,
    authorize: async () => ({ apiKey: await access(session) }),
    reportTask: async id => { job.taskId = z.uuid().parse(id); },
  });
}

async function track(job: Job, result: Promise<MusicResult | MediaAsset[]>) {
  try {
    const output = await result;
    const assets = Array.isArray(output) ? output : output.kind === "media" ? output.assets : [];
    const found = assets.filter(asset => asset.mediaType === mediaTypes[job.kind]);
    job.assets = job.kind === "picture" ? holdImages(job, found) : found.filter(asset => asset.type === "url");
    if ((job.kind !== "picture" && !job.taskId) || !job.assets.length) reject(502, "产物暂不可用，请查询原任务");
    job.task = { requestId: job.task.requestId, state: "done", count: job.assets.length };
  } catch (cause) {
    const info = cause as Error & { code?: string; httpStatus?: number; upstreamTerminal?: boolean; upstreamRejected?: boolean; noCharge?: boolean };
    // 图片同步返回，网关答复失败就不会再有结果。520 以上是网关前面的代理超时，网关可能还在生成。
    const answered = job.kind === "picture" && !!info.httpStatus && info.httpStatus < 520;
    const terminal = info.code !== "E_RESULT_MISSING" && (info.upstreamTerminal || info.upstreamRejected || info.noCharge || answered);
    hold(job, 0);
    job.task = {
      requestId: job.task.requestId, state: terminal ? "failed" : "unknown",
      message: safeReason(info.message || "任务状态未确认") + (info.noCharge ? "（未扣费）" : ""),
    };
  } finally {
    job.updated = Date.now();
  }
}

async function generateFromAudio(session: Session, job: Job, request: MusicRequest, model: NewApiMediaModel, files: Reference[]) {
  // 来源上传失败时还没有派发生成请求。已上传的来源由网关的临时租约回收。
  try {
    const sources: MusicSource[] = [];
    for (const [index, file] of files.entries()) {
      const local = request.input.sources?.[index];
      if (local?.kind !== "upload") reject(400, "缺少音源上传请求编号");
      sources.push(await uploadAudio(session, file, local.uploadId));
    }
    request.input.sources = sources;
    validateNewApiMediaRequest(model, "audio", request);
  } catch (cause) {
    const message = (cause as { status?: number }).status ? (cause as Error).message : "参考音频上传中断";
    throw Object.assign(new Error(message), { upstreamRejected: true });
  }
  return provider(session, job, model).generateMusic(request);
}

export async function generate(session: Session, body: Submission, files: Reference[] = []) {
  const { requestId, kind, params } = body;
  const item = (await catalog(session)).find(entry => entry.view.modelId === params.modelId && entry.view.kind === kind);
  if (!item) reject(400, "模型已下线或不可用，请重选");
  const jobs = queue(session);
  if (jobs.has(requestId)) reject(409, "该请求已经提交，请查询原任务");
  const { provider: model } = item;
  if (kind === "music") {
    if (body.images?.length) reject(400, "音乐生成不接受图片");
    const error = musicReferenceError(item.view, !!params.custom, files.map(file => file.kind));
    if (error) reject(400, error);
    // 先用本次音源上传请求编号校验完整草稿，收到网关回执后再绑定真实来源。
    const uploads = files.map(() => ({ kind: "upload" as const, uploadId: randomUUID() }));
    const request = musicRequest(body, model, uploads);
    validateNewApiMediaRequest(model, "audio", request);
    const job = start(session, requestId, kind);
    void track(job, files.length ? generateFromAudio(session, job, request, model, files)
      : provider(session, job, model).generateMusic(request));
    return job.task;
  }
  if (kind === "picture") {
    const request = pictureRequest(body, item, files);
    validateNewApiMediaRequest(model, "image", request);
    reserve(jobs);
    const job = start(session, requestId, kind);
    hold(job, reservedBytes);
    void track(job, provider(session, job, model).generateImage(request));
    return job.task;
  }
  const request = videoRequest(body, item, files);
  validateNewApiMediaRequest(model, "video", request);
  const job = start(session, requestId, kind);
  void track(job, provider(session, job, model).generateVideo(request));
  return job.task;
}

// 图片同步返回，没有异步任务。提交时就失败的音乐和视频也没有。这时网关不给 mediaType，按接口识别。
const endpointTypes: Record<string, "image" | "video" | "music"> = {
  "image-generation": "image", "image-edit": "image", "openai-video": "video", "video-generation": "video", music: "music",
};
const record = z.union([
  z.object({
    requestId: z.uuid(), taskId: z.uuid().nullable(), entryId: z.string().min(1), endpoint: z.string(),
    mediaType: z.enum(["video", "music"]).nullable(), taskState: z.string().nullish(),
    outcome: z.string().nullish(), finishedAt: z.string().nullish(),
  }),
  z.object({
    object: z.literal("request"), requestId: z.uuid(), id: z.uuid(), modelId: z.string().min(1),
    mediaType: z.literal("video"), taskBound: z.boolean().optional(),
    state: z.enum(["running", "succeeded", "unknown", "failed", "cancelled"]),
  }).transform(item => ({
    requestId: item.requestId, taskId: item.taskBound ? item.id : null, entryId: item.modelId,
    mediaType: item.mediaType, taskState: item.state, endpoint: "openai-video", outcome: null, finishedAt: null,
  })),
]);

export async function status(session: Session, requestId: string, recover = false) {
  const jobs = queue(session);
  const known = jobs.get(requestId);
  if (known && (!recover || known.task.state === "running" || known.task.state === "failed")) return known.task;
  // 图片只有这里存着，网页下载中断后仍从内存取。
  if (known?.kind === "picture" && known.assets?.length) return known.task;
  let saved: z.infer<typeof record>;
  try {
    saved = record.parse(await query(session, `/v1/requests/${requestId}`));
  } catch (cause) {
    if ((cause as { status?: number }).status !== 404) throw cause;
    if (known?.kind === "picture") return { requestId, state: "failed", message: "网关没有收到这次提交，可以重新生成" };
    if (!known && !jobs.has(requestId)) {
      return { requestId, state: "unknown", missing: true, message: "网关未查到该提交，可沿用原编号重新上传" };
    }
    throw cause;
  }
  const mediaType = saved.mediaType ?? endpointTypes[saved.endpoint];
  if (!mediaType) reject(409, "任务信息不一致");
  const kind = mediaType === "image" ? "picture" : mediaType;
  if (saved.requestId !== requestId || (known && known.kind !== kind)) reject(409, "任务信息不一致");
  if (saved.taskState === "failed" || saved.taskState === "cancelled") {
    return { requestId, state: "failed", message: "原任务未成功" };
  }
  if (!saved.taskId && saved.finishedAt && saved.outcome !== "completed") {
    return { requestId, state: "failed", message: "原任务未成功" };
  }
  if (kind === "picture") return { requestId, state: "failed", message: lostPicture };
  if (!saved.taskId) reject(409, "尚未确认任务编号，请稍后查询");
  const other = jobs.get(requestId);
  if (other && other !== known) return other.task;
  const job = start(session, requestId, kind);
  job.taskId = saved.taskId;
  const music = kind === "music";
  const model: NewApiMediaModel = {
    modelId: saved.entryId, type: music ? "audio" : "video", protocol: music ? "newApiMusicAsync" : "newApiVideoAsync",
    videoEndpoint: saved.endpoint === "video-generation" ? "video-generation" : undefined,
  };
  const client = provider(session, job, model);
  void track(job, music ? client.recoverMusic({ taskId: saved.taskId }) : client.recoverVideo(saved.taskId));
  return job.task;
}

const policySchema = z.strictObject({
  requestId: z.uuid(), taskId: z.uuid(), userId: z.uuid(), sessionId: z.uuid(),
  tenant: z.string(), mediaType: z.enum(["video", "music"]), origins: z.array(z.string()),
});

export async function asset(session: Session, requestId: string, index: number, res: Response) {
  const job = queue(session).get(requestId);
  const item = job?.assets?.[index];
  if (!job || job.task.state !== "done" || !item) reject(404, "请先查询任务");
  if (item.type === "binary") {
    const { data, mimeType } = item;
    const step = 256 * 1024;
    async function* parts() {
      for (let offset = 0; offset < data.length; offset += step) yield data.subarray(offset, offset + step);
    }
    // 代理不缓冲，全部写完才算取走。下载中断的图片要留着，不能先让位。
    res.set({ "Content-Type": mimeType, "Content-Length": String(data.length), "X-Accel-Buffering": "no" });
    await pipeline(parts(), res);
    if (job.held) taken.add(job);
    return;
  }
  if (item.type !== "url") reject(404, "请先查询任务");
  const url = new URL(item.url);
  // 图片地址由网关核对过来源后随响应给出，没有单独的下载授权。
  if (job.kind !== "picture") {
    const policy = policySchema.parse(await query(session, `/v1/requests/${requestId}/downloadPolicy`));
    if (policy.requestId !== requestId || policy.taskId !== job.taskId || policy.userId !== session.account.id ||
        policy.tenant !== session.account.tenant || policy.sessionId !== session.sid || policy.mediaType !== job.kind ||
        !policy.origins.includes(url.origin)) reject(403, "产物下载授权无效");
  }
  if (url.protocol !== "https:") reject(403, "产物下载授权无效");
  const stop = new AbortController();
  res.once("close", () => stop.abort());
  const download = createSafeOutboundFetch([url.origin], maxMediaSize, { timeoutMs: 120000 });
  const response = await download(url, { signal: AbortSignal.any([session.lifetime.signal, stop.signal]) });
  if (response.status !== 200 || !response.body) reject(502, "产物下载失败，请查询原任务");
  const reader = response.body.getReader();
  const mediaType = item.mediaType;
  async function* chunks() {
    let head = Buffer.alloc(0);
    let size = 0;
    let checked = false;
    try {
      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        if (size + value.length > maxMediaSize) reject(413, "生成产物过大");
        size += value.length;
        if (!checked) {
          head = Buffer.concat([head, value]);
          if (head.length < 16) continue;
          const mime = detectMimeType(head, "");
          if (!isSupportedMediaMime(mime, mediaType)) reject(502, "产物格式无效");
          checked = true;
          res.type(mime);
          yield head;
          head = Buffer.alloc(0);
        } else yield value;
      }
      if (size < 16) reject(502, "生成产物不完整");
    } finally {
      await reader.cancel();
    }
  }
  await pipeline(chunks(), res);
}
