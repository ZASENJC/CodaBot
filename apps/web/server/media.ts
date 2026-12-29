import { z } from "zod";
import type { Response } from "express";
import { pipeline } from "node:stream/promises";
import { createSafeOutboundFetch } from "@coda/identity/oidc";
import { detectMimeType, isSupportedMediaMime, maxMediaSize } from "@coda/media/assets";
import { buildMusicInput } from "@coda/music/validation";
import type { MediaAsset, MediaInput, VideoRequest, MusicResult } from "@coda/providers/types";
import { createNewApiMediaProvider, validateNewApiMediaRequest, type NewApiMediaModel } from "@coda/providers/media/newApi";
import { safeReason } from "@coda/providers/compat";
import { access, gateway, reject, type Session } from "./auth";
import { catalog, fetchGateway, query } from "./catalog";
import type { Task, Submission, Kind } from "../src/types";

export const submission = {
  requestId: z.uuid(),
  kind: z.enum(["music", "video"]),
  params: z.strictObject({
    modelId: z.string().min(1).max(256), prompt: z.string().max(16000),
    custom: z.boolean().optional(), instrumental: z.boolean().optional(),
    title: z.string().max(256).optional(), style: z.string().max(4000).optional(),
    lyrics: z.string().max(16000).optional(), variantId: z.string().max(128).optional(),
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
  if (detectMimeType(Buffer.from(data.slice(0, 32), "base64"), "") !== mimeType) reject(400, "参考图格式无效");
  return { type: "base64", mimeType, data };
}

function videoRequest({ params, images = [] }: Submission, model: NewApiMediaModel): VideoRequest {
  const { modelId, prompt, ratio, resolution, duration, generateAudio } = params;
  const frames = images.map(reference);
  const request: VideoRequest = { model: modelId, prompt, ratio, resolution, duration, generateAudio };
  if (!frames.length) return request;
  const modes = Array.isArray(model.mode) ? model.mode : [];
  const mode = frames.length === 1 ? ["singleImage", "endFrameOptional", "startFrameOptional"]
    : frames.length === 2 ? ["startEndRequired", "endFrameOptional", "startFrameOptional"] : [];
  const frameMode = mode.find(item => modes.includes(item)) as VideoRequest["mode"];
  if (frameMode) return { ...request, mode: frameMode, firstFrame: frames[0], lastFrame: frames[1] };
  return { ...request, images: frames };
}

function musicRequest({ params, requestId }: Submission, model: NewApiMediaModel) {
  const music = model.music;
  if (!music) reject(400, "所选模型不支持音乐创作");
  const { modelId, prompt, style, title, lyrics, instrumental, custom, variantId } = params;
  const mode = custom || music.customOnly || music.simpleMode === false ? "custom" : "simple";
  try {
    const input = buildMusicInput({
      op: "generate", modelId, mode, variantId, instrumental,
      ...(mode === "custom" ? { title, style, lyrics }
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

export async function generate(session: Session, body: Submission) {
  const { requestId, kind, params } = body;
  const item = (await catalog(session)).find(entry => entry.view.modelId === params.modelId && entry.view.kind === kind);
  if (!item) reject(400, "模型已下线或不可用，请重选");
  const jobs = queue(session);
  if (jobs.has(requestId)) reject(409, "该请求已经提交，请查询原任务");
  const { provider: model } = item;
  if (kind === "music") {
    if (body.images?.length) reject(400, "音乐生成不接受图片");
    const request = musicRequest(body, model);
    validateNewApiMediaRequest(model, "audio", request);
    const job = start(session, requestId, kind);
    void track(job, provider(session, job, model).generateMusic(request));
    return job.task;
  }
  const request = videoRequest(body, model);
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
  const saved = record.parse(await query(session, `/v1/requests/${requestId}`));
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
