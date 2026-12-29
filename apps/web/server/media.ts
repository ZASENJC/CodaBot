import { randomUUID } from "node:crypto";
import { z } from "zod";
import type { Response } from "express";
import { pipeline } from "node:stream/promises";
import { createSafeOutboundFetch } from "@coda/identity/oidc";
import { detectMimeType, isSupportedMediaMime, maxMediaSize } from "@coda/media/assets";
import type { MusicSource } from "@coda/music/types";
import { buildMusicInput } from "@coda/music/validation";
import type { MediaAsset, MediaInput, VideoRequest, MusicResult, MusicRequest } from "@coda/providers/types";
import { createNewApiMediaProvider, validateNewApiMediaRequest, type NewApiMediaModel } from "@coda/providers/media/newApi";
import { safeReason } from "@coda/providers/compat";
import { access, gateway, reject, type Session } from "./auth";
import { catalog, fetchGateway, query, type Choice } from "./catalog";
import { uploadAudio, type Reference } from "./references";
import { videoOptions, musicReferenceError, type ReferenceKind } from "../src/references";
import type { Task, Submission, Kind } from "../src/types";

export const submission = {
  requestId: z.uuid(),
  kind: z.enum(["music", "video"]),
  params: z.strictObject({
    modelId: z.string().min(1).max(256), prompt: z.string().max(16000),
    custom: z.boolean().optional(), instrumental: z.boolean().optional(),
    title: z.string().max(256).optional(), style: z.string().max(4000).optional(),
    lyrics: z.string().max(16000).optional(), variantId: z.string().max(128).optional(),
    videoMode: z.string().max(256).optional(),
    negativeTags: z.string().max(1000).optional(), vocalGender: z.enum(["m", "f"]).optional(),
    duration: z.number().int().positive().max(3600).optional(),
    resolution: z.string().max(32).optional(), ratio: z.string().max(16).optional(),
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
  if (mode === "startFrameOptional" && frames.length === 1) return { ...request, lastFrame: frames[0] };
  return { ...request, firstFrame: frames[0], lastFrame: frames[1] };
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
  updated: number;
};
const queues = new WeakMap<Session, Map<string, Job>>();

function queue(session: Session) {
  let jobs = queues.get(session);
  if (!jobs) {
    jobs = new Map();
    queues.set(session, jobs);
  }
  for (const [id, job] of jobs) {
    if (job.task.state !== "running" && Date.now() - job.updated > 15 * 60000) jobs.delete(id);
  }
  return jobs;
}

function start(session: Session, requestId: string, kind: Kind) {
  const jobs = queue(session);
  if (jobs.size >= 256 || [...jobs.values()].filter(item => item.task.state === "running").length >= 16) {
    reject(429, "任务较多，请稍后再试");
  }
  const job: Job = { kind, task: { requestId, state: "running" }, updated: Date.now() };
  jobs.set(requestId, job);
  return job;
}

function provider(session: Session, job: Job, model: NewApiMediaModel, videoPath?: string) {
  const send: typeof fetch = Object.assign(async (input: Parameters<typeof fetch>[0], init?: RequestInit) => {
    const url = new URL(input instanceof Request ? input.url : String(input));
    if (videoPath && /^\/v1\/videos(?:\/|$)/.test(url.pathname)) {
      url.pathname = url.pathname.replace("/v1/videos", videoPath);
    }
    const response = await fetchGateway(url, init);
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
    const type = job.kind === "music" ? "audio" : "video";
    job.assets = assets.filter(asset => asset.mediaType === type && asset.type === "url");
    if (!job.taskId || !job.assets.length) reject(502, "产物暂不可用，请查询原任务");
    job.task = { requestId: job.task.requestId, state: "done", count: job.assets.length };
  } catch (cause) {
    const info = cause as Error & { code?: string; upstreamTerminal?: boolean; upstreamRejected?: boolean; noCharge?: boolean };
    const terminal = info.code !== "E_RESULT_MISSING" && (info.upstreamTerminal || info.upstreamRejected || info.noCharge);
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
  const request = videoRequest(body, item, files);
  validateNewApiMediaRequest(model, "video", request);
  const job = start(session, requestId, kind);
  void track(job, provider(session, job, model, item.videoPath).generateVideo(request));
  return job.task;
}

const record = z.union([
  z.object({
    requestId: z.uuid(), taskId: z.uuid().nullable(), entryId: z.string().min(1), endpoint: z.string(),
    mediaType: z.enum(["video", "music"]), taskState: z.string().nullish(),
  }),
  z.object({
    object: z.literal("request"), requestId: z.uuid(), id: z.uuid(), modelId: z.string().min(1),
    mediaType: z.literal("video"), taskBound: z.boolean().optional(),
    state: z.enum(["running", "succeeded", "unknown", "failed", "cancelled"]),
  }).transform(item => ({
    requestId: item.requestId, taskId: item.taskBound ? item.id : null, entryId: item.modelId,
    mediaType: item.mediaType, taskState: item.state, endpoint: "openai-video",
  })),
]);

export async function status(session: Session, requestId: string, recover = false) {
  const jobs = queue(session);
  const known = jobs.get(requestId);
  if (known && (!recover || known.task.state === "running" || known.task.state === "failed")) return known.task;
  let saved: z.infer<typeof record>;
  try {
    saved = record.parse(await query(session, `/v1/requests/${requestId}`));
  } catch (cause) {
    if (!known && !jobs.has(requestId) && (cause as { status?: number }).status === 404) {
      return { requestId, state: "unknown", missing: true, message: "网关未查到该提交，可沿用原编号重新上传" };
    }
    throw cause;
  }
  if (saved.requestId !== requestId || (known && known.kind !== saved.mediaType)) reject(409, "任务信息不一致");
  if (saved.taskState === "failed" || saved.taskState === "cancelled") {
    return { requestId, state: "failed", message: "原任务未成功" };
  }
  if (!saved.taskId) reject(409, "尚未确认任务编号，请稍后查询");
  const other = jobs.get(requestId);
  if (other && other !== known) return other.task;
  const job = start(session, requestId, saved.mediaType);
  job.taskId = saved.taskId;
  const music = saved.mediaType === "music";
  const model: NewApiMediaModel = {
    modelId: saved.entryId, type: music ? "audio" : "video", protocol: music ? "newApiMusicAsync" : "newApiVideoAsync",
  };
  const client = provider(session, job, model, saved.endpoint === "video-generation" ? "/v1/video/generations" : undefined);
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
  if (!job || job.task.state !== "done" || !item || item.type !== "url") reject(404, "请先查询任务");
  const policy = policySchema.parse(await query(session, `/v1/requests/${requestId}/downloadPolicy`));
  const url = new URL(item.url);
  if (policy.requestId !== requestId || policy.taskId !== job.taskId || policy.userId !== session.account.id ||
      policy.tenant !== session.account.tenant || policy.sessionId !== session.sid || policy.mediaType !== job.kind ||
      url.protocol !== "https:" || !policy.origins.includes(url.origin)) reject(403, "产物下载授权无效");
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
