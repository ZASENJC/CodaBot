import type { CompatHttpTransport, CompatModelSpec, EndpointStyle, MediaAsset, VideoRequest } from "./types";
import { failure, videoAdapterId, invalid, isAllowedRelativeMediaPath, isExternalAsset, malformed, mediaInputToDataOrUrl, resolveModelVendor, resultUrl, safeReason, taskIdSchema } from "./endpoints";
import { findVideoChannelAdapter } from "./videoChannels";

function parseReferenceLimits(entries: readonly unknown[]): Map<string, number> | null {
  if (!entries.length) return null;
  const map = new Map<string, number>();
  for (const item of entries) {
    if (typeof item !== "string") return null;
    const match = /^(image|video|audio)Reference:([1-9]\d*)$/.exec(item);
    if (!match || map.has(match[1]!)) return null;
    map.set(match[1]!, Number(match[2]));
  }
  return map;
}

type ReferenceMatchResult =
  | { kind: "matched"; limits: Map<string, number> }
  | { kind: "invalid" | "unsupported" | "exceeded" };

function matchDeclaredReferenceLimits(modes: readonly unknown[], requested: readonly unknown[]): ReferenceMatchResult {
  const reqMap = parseReferenceLimits(requested);
  if (!reqMap) return { kind: "invalid" };
  const declMaps = modes.flatMap(entry => {
    if (!Array.isArray(entry)) return [];
    const parsed = parseReferenceLimits(entry);
    return parsed ? [parsed] : [];
  });
  for (const declMap of declMaps) {
    if ([...reqMap].every(([kind, limit]) => limit <= (declMap.get(kind) ?? 0))) {
      return { kind: "matched", limits: reqMap };
    }
  }
  const kindSupported = [...reqMap.keys()].every(kind => declMaps.some(declMap => declMap.has(kind)));
  return { kind: kindSupported ? "exceeded" : "unsupported" };
}

export function assertCompatVideoRequest(model: CompatModelSpec, request: VideoRequest): void {
  const adapterModelId = videoAdapterId(model.modelId, model.upstreamModelId);
  const adapter = findVideoChannelAdapter(adapterModelId);
  assertDeclaredVideoRequest(model, request, Boolean(adapter));
  // 后台 specs 决定可选能力（分辨率已在上面按声明校验）；所属渠道适配器再拦截上游插件必然拒绝的其他组合，避免预扣后才被上游 400。
  adapter?.assertRequest({ ...request, model: adapterModelId }, { declaredResolution: true });
}

function assertDeclaredVideoRequest(model: CompatModelSpec, request: VideoRequest, hasChannelAdapter = false): void {
  if (model.type !== "video" || model.protocol !== "newApiVideoAsync" || request.model !== model.modelId) invalid("所选媒体模型或协议不匹配");
  if (request.other && Object.keys(request.other).length) invalid("站点媒体协议不接受扩展参数");
  if (!request.prompt.trim()) invalid("请输入视频提示词");
  const modes = Array.isArray(model.mode) ? model.mode : [];
  const hasReferences = Boolean(request.images?.length || request.videos?.length || request.audios?.length);
  const first = request.firstFrame;
  const last = request.lastFrame;
  const imageCount = (request.images?.length ?? 0) + Number(!!first) + Number(!!last);
  if (model.maxReferences !== undefined && imageCount > model.maxReferences) invalid("参考图片数量超出模型声明");
  const declaredReferenceTuples = modes.filter((entry): entry is unknown[] => Array.isArray(entry));
  const defaultReferenceMode = declaredReferenceTuples.find(entry => {
    const limits = parseReferenceLimits(entry);
    return Boolean(limits
      && (request.images?.length ?? 0) <= (limits.get("image") ?? 0)
      && (request.videos?.length ?? 0) <= (limits.get("video") ?? 0)
      && (request.audios?.length ?? 0) <= (limits.get("audio") ?? 0));
  }) ?? declaredReferenceTuples[0];
  const mode = request.mode ?? (last ? "endFrameOptional" : first ? "singleImage" : hasReferences && defaultReferenceMode ? defaultReferenceMode : "text");
  const referenceMatch = Array.isArray(mode) ? matchDeclaredReferenceLimits(modes, mode) : null;
  if (hasReferences) {
    if (!declaredReferenceTuples.length) invalid("当前视频模型未声明通用参考素材能力");
    if (!referenceMatch) invalid("所选视频生成方式不支持通用参考素材");
    if (referenceMatch.kind !== "matched") {
      return invalid(referenceMatch.kind === "invalid" ? "所选视频生成方式未在模型目录中声明"
        : referenceMatch.kind === "unsupported" ? "当前视频模型未声明通用参考素材能力"
          : "参考素材数量超出模型声明");
    }
    for (const [name, items] of [["image", request.images], ["video", request.videos], ["audio", request.audios]] as const) {
      if ((items?.length ?? 0) > (referenceMatch.limits.get(name) ?? 0)) invalid("参考素材数量超出模型声明");
    }
  } else if (referenceMatch) {
    if (!declaredReferenceTuples.length || referenceMatch.kind === "unsupported") invalid("当前视频模型未声明通用参考素材能力");
    if (referenceMatch.kind === "invalid") invalid("所选视频生成方式未在模型目录中声明");
    if (referenceMatch.kind === "exceeded") invalid("参考素材数量超出模型声明");
    invalid("参考生视频需要至少提供一个参考素材");
  }
  const capabilities = model as CompatModelSpec & { watermark?: boolean };
  const strictRatios = hasChannelAdapter || model.strictRatios !== false;
  const strictDurations = hasChannelAdapter || model.strictDurations !== false;
  const strictResolutions = hasChannelAdapter || model.strictResolutions !== false;
  const ratios = model.ratio ?? model.imageRatios;
  if (request.ratio !== undefined) {
    if (request.ratio === "adaptive" && model.adaptiveRequiresInput && !hasReferences && !first && !last) {
      invalid("自适应比例需要参考素材");
    }
    const ratioOk = strictRatios
      ? (ratios ? ratios.includes(request.ratio) : hasChannelAdapter)
      : (/^[1-9]\d{0,3}:[1-9]\d{0,3}$/.test(request.ratio) || request.ratio === "adaptive");
    if (!ratioOk) invalid("当前视频模型未声明比例或水印参数");
  }
  if (request.watermark !== undefined && capabilities.watermark !== true) invalid("当前视频模型未声明比例或水印参数");
  if (!Array.isArray(mode) && (typeof mode !== "string" || !modes.includes(mode))) {
    if (request.mode === undefined && mode === "text" && declaredReferenceTuples.length) invalid("当前视频模型不支持纯文生视频，请提供参考素材");
    invalid("所选视频生成方式未在模型目录中声明");
  }
  if (mode === "text" && (first || last)) invalid("文生视频不能携带首尾帧");
  if (mode === "singleImage" && (!first || last)) invalid("单图生成需要一张首帧且不能使用尾帧");
  if (mode === "startEndRequired" && (!first || !last)) invalid("首尾帧生成需要同时提供首帧和尾帧");
  if (mode === "endFrameOptional" && !first) invalid("该生成方式需要提供首帧");
  if (mode === "startFrameOptional" && !first && !last) invalid("该生成方式至少需要一帧图片");
  if (request.duration !== undefined || request.resolution !== undefined) {
    const durationValid = request.duration === undefined
      || (Number.isInteger(request.duration) && request.duration >= 1 && request.duration <= 3600);
    const resolutionValid = request.resolution === undefined
      || (request.resolution.trim().length >= 1 && request.resolution.trim().length <= 64);
    if (!strictDurations && !durationValid) invalid("视频时长须为 1 到 3600 秒的整数");
    if (!strictResolutions && !resolutionValid) invalid("视频分辨率无效");
    if (strictDurations || strictResolutions) {
      if (!model.durationResolutionMap?.length) invalid("当前视频模型未声明时长或分辨率能力");
      // 条目声明 modes 时只适用于这些生成方式。
      const entries = model.durationResolutionMap.filter(entry => !entry.modes || (typeof mode === "string" && entry.modes.includes(mode)));
      const matched = entries.some(entry =>
        (request.duration === undefined || (strictDurations ? entry.duration.includes(request.duration) : durationValid))
        && (request.resolution === undefined || (strictResolutions ? entry.resolution.includes(request.resolution) : resolutionValid)),
      );
      if (!matched) invalid("所选视频时长与分辨率组合未在模型目录中声明");
    }
  }
  if (request.generateAudio !== undefined && model.audio !== "optional" && (model.audio !== true || !request.generateAudio)) invalid("当前视频模型未声明可选音频能力");
}

export function buildSeedanceArkPayload(request: VideoRequest) {
  return {
    model: request.model,
    content: [
      { type: "text", text: request.prompt.trim() },
      ...(request.firstFrame ? [{ type: "image_url", image_url: { url: mediaInputToDataOrUrl(request.firstFrame, "image") }, role: "first_frame" }] : []),
      ...(request.lastFrame ? [{ type: "image_url", image_url: { url: mediaInputToDataOrUrl(request.lastFrame, "image") }, role: "last_frame" }] : []),
      ...(request.images ?? []).map(image => ({ type: "image_url", image_url: { url: mediaInputToDataOrUrl(image, "image") }, role: "reference_image" })),
    ],
    ...(request.duration === undefined ? {} : { duration: request.duration }),
    ...(request.resolution === undefined ? {} : { resolution: request.resolution }),
    ...(request.ratio === undefined ? {} : { ratio: request.ratio }),
    ...(request.generateAudio === undefined ? {} : { generate_audio: request.generateAudio }),
    ...(request.watermark === undefined ? {} : { watermark: request.watermark }),
  };
}

export function buildHailuoOfficialPayload(request: VideoRequest) {
  return {
    model: request.model, prompt: request.prompt.trim(),
    ...(request.firstFrame ? { first_frame_image: mediaInputToDataOrUrl(request.firstFrame, "image") } : {}),
    ...(request.lastFrame ? { last_frame_image: mediaInputToDataOrUrl(request.lastFrame, "image") } : {}),
    ...(request.images?.length ? { subject_reference: [{ type: "character", image: request.images.map(image => mediaInputToDataOrUrl(image, "image")) }] } : {}),
    ...(request.duration === undefined ? {} : { duration: request.duration }),
    ...(request.resolution === undefined ? {} : { resolution: request.resolution }),
  };
}

export function buildUnifiedVideoPayload(request: VideoRequest) {
  const first = request.firstFrame ? mediaInputToDataOrUrl(request.firstFrame, "image") : undefined;
  const last = request.lastFrame ? mediaInputToDataOrUrl(request.lastFrame, "image") : undefined;
  const referenceImages = (request.images ?? []).map(image => mediaInputToDataOrUrl(image, "image"));
  const mediaContent = [
    ...(first ? [{ type: "image_url", image_url: { url: first }, role: "first_frame" }] : []),
    ...(last ? [{ type: "image_url", image_url: { url: last }, role: "last_frame" }] : []),
    ...referenceImages.map(url => ({ type: "image_url", image_url: { url }, role: "reference_image" })),
    ...(request.videos ?? []).map(video => ({ type: "video_url", video_url: { url: mediaInputToDataOrUrl(video, "video") }, role: "reference_video" })),
    ...(request.audios ?? []).map(audio => ({ type: "audio_url", audio_url: { url: mediaInputToDataOrUrl(audio, "audio") }, role: "reference_audio" })),
  ];
  const trimmedPrompt = request.prompt.trim();
  const content = mediaContent.length
    ? [
        ...(trimmedPrompt ? [{ type: "text", text: trimmedPrompt }] : []),
        ...mediaContent,
      ]
    : [];
  const frameFields = {
    ...(first ? {
      first_frame_image: first,
      first_frame: first,
      image: first,
      ...(!last ? { input_reference: first } : {}),
    } : {}),
    ...(last ? { last_frame_image: last, last_frame: last } : {}),
    ...(referenceImages.length ? { images: referenceImages, reference_images: referenceImages } : {}),
  };
  const ratioFields = request.ratio === undefined ? {} : { ratio: request.ratio, aspect_ratio: request.ratio };
  const metadata = {
    ...(content.length ? { content } : {}),
    ...frameFields,
    ...(request.resolution === undefined ? {} : { resolution: request.resolution }),
    ...ratioFields,
    ...(request.generateAudio === undefined ? {} : { generate_audio: request.generateAudio }),
    ...(request.watermark === undefined ? {} : { watermark: request.watermark, aigc_watermark: request.watermark }),
  };
  return {
    model: request.model, prompt: request.prompt,
    ...(request.duration === undefined ? {} : { duration: request.duration, seconds: String(request.duration) }),
    ...(request.resolution === undefined ? {} : { resolution: request.resolution }),
    ...ratioFields,
    ...frameFields,
    ...(content.length ? { content } : {}),
    ...(request.generateAudio === undefined ? {} : { generate_audio: request.generateAudio }),
    ...(request.watermark === undefined ? {} : { watermark: request.watermark }),
    ...(Object.keys(metadata).length ? { metadata } : {}),
  };
}

type VideoArtifactEntry = { type?: unknown; content_url?: unknown; mime_type?: unknown };
type VideoResponseData = { id?: unknown; task_id?: unknown; taskId?: unknown; status?: unknown; state?: unknown; fail_reason?: unknown; error?: { message?: unknown }; video_url?: unknown };
type VideoResponse = { id?: unknown; task_id?: unknown; taskId?: unknown; status?: unknown; state?: unknown; fail_reason?: unknown; error?: { message?: unknown }; base_resp?: { status_code?: unknown; status_msg?: unknown }; content?: { video_url?: unknown }; output?: { video_url?: unknown }; data?: VideoResponseData | { url?: unknown }[]; file?: { download_url?: unknown }; file_id?: unknown; result_url?: unknown; download_url?: unknown; video_url?: unknown; url?: unknown; artifacts?: VideoArtifactEntry[] };

function parseVideoResponse(raw: unknown, expectedTaskId?: string, submission = false, allowMissingStatus = false) {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) malformed("视频任务响应或标识无效");
  const task = raw as VideoResponse;
  if (task.base_resp?.status_code !== undefined && task.base_resp.status_code !== 0) {
    const reason = safeReason(typeof task.base_resp.status_msg === "string" ? task.base_resp.status_msg : "");
    throw failure(`上游视频生成未成功${reason ? `：${reason}` : ""}`, 400, { upstreamTerminal: true });
  }
  const dataObj = task.data && typeof task.data === "object" && !Array.isArray(task.data) ? task.data : undefined;
  const id = task.id ?? task.task_id ?? task.taskId ?? dataObj?.id ?? dataObj?.task_id ?? dataObj?.taskId;
  if ((submission || id !== undefined) && !taskIdSchema.safeParse(id).success) malformed("视频任务响应或标识无效");
  if (expectedTaskId !== undefined && id !== undefined && id !== expectedTaskId) malformed("视频任务响应或标识无效");
  const statusOf = (item: VideoResponseData | undefined) => [item?.status, item?.state]
    .find((value): value is string => typeof value === "string" && !!value.trim() && value.trim() !== "200")
    ?.trim().toLowerCase();
  const outer = statusOf(task);
  const status = !outer || outer === "success" ? statusOf(dataObj) ?? outer : outer;
  if (submission && allowMissingStatus && [task.status, task.state, dataObj?.status, dataObj?.state].every(value => value === undefined)) {
    return { task, id: id as string, complete: false };
  }
  if (!status || status.length > 64) malformed("视频任务返回了异常状态");
  if (["failed", "fail", "failure", "error", "rejected", "cancelled", "canceled", "expired", "blocked", "timeout", "aborted"].includes(status)) {
    const message = task.error?.message ?? task.fail_reason ?? dataObj?.error?.message ?? dataObj?.fail_reason;
    const reason = safeReason(typeof message === "string" ? message : "");
    throw failure(`上游视频生成未成功${reason ? `：${reason}` : ""}`, 400, { upstreamTerminal: true });
  }
  if (["succeeded", "succeed", "completed", "success", "done", "finished"].includes(status)) return { task, id: id as string, complete: true };
  if (!["queued", "pending", "processing", "in_progress", "running", "submitted", "not_start", "not_started", "queueing", "preparing", "accepted", "waiting", "created", "in_queue", "generating", "started", "retrieving", "reconciling"].includes(status)) malformed("视频任务返回了异常状态");
  return { task, id: id as string, complete: false };
}

function videoAsset(url: unknown, mimeType = "video/mp4"): MediaAsset[] {
  return [{ mediaType: "video", type: "url", url: resultUrl(url), mimeType }];
}

async function readVideoBytes(response: Response, maxBytes: number): Promise<Uint8Array> {
  const declared = Number(response.headers.get("content-length"));
  if (Number.isFinite(declared) && declared > maxBytes) { await response.body?.cancel(); invalid("视频结果超过大小限制", 413); }
  const reader = response.body?.getReader();
  if (!reader) return new Uint8Array();
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > maxBytes) invalid("视频结果超过大小限制", 413);
      chunks.push(value);
    }
  } finally { try { await reader.cancel(); } catch {} }
  return Buffer.concat(chunks, size);
}

function findVideoUrl(containers: unknown[], keys: string[]): string | undefined {
  for (const key of keys) {
    for (const value of containers) {
      if (!value || typeof value !== "object" || Array.isArray(value)) continue;
      const candidate = (value as Record<string, unknown>)[key];
      if (typeof candidate === "string" && candidate.trim()) return candidate.trim();
    }
  }
}

async function videoAssetFromValue(transport: CompatHttpTransport, value: unknown, mimeType = "video/mp4"): Promise<MediaAsset[]> {
  if (transport.isCustom && transport.downloadCustom && typeof value === "string") {
    const trimmed = value.trim();
    const target = trimmed.startsWith("/") && !trimmed.startsWith("//")
      ? (isAllowedRelativeMediaPath(trimmed) ? trimmed : malformed("生成结果下载地址无效"))
      : resultUrl(trimmed);
    if (isExternalAsset(target, transport.customOrigin)) return videoAsset(target, mimeType);
    const response = await transport.downloadCustom(target);
    const respMime = (response.headers.get("content-type") ?? "").split(";")[0]!.trim().toLowerCase();
    if (respMime === "application/json" || respMime.startsWith("text/")) {
      await response.body?.cancel().catch(() => {});
      malformed("视频接口返回了无效内容");
    }
    const bytes = await readVideoBytes(response, transport.outputSizeLimit);
    if (!bytes.byteLength) malformed("视频接口返回了空内容");
    const resolvedMime = !respMime || respMime === "application/octet-stream" ? mimeType : respMime;
    return [{ mediaType: "video", type: "binary", data: bytes, mimeType: resolvedMime }];
  }
  return videoAsset(value, mimeType);
}

async function videoArtifacts(transport: CompatHttpTransport, taskId: string, task: VideoResponse): Promise<MediaAsset[]> {
  const dataObj = task.data && typeof task.data === "object" && !Array.isArray(task.data) ? task.data : undefined;
  const firstDataObj = Array.isArray(task.data) ? task.data[0] : undefined;
  const containers = [task.content, task.output, dataObj, firstDataObj, task.file, task];
  const direct = findVideoUrl(containers, ["video_url", "videoUrl", "download_url", "result_url"]);
  if (direct !== undefined) return videoAssetFromValue(transport, direct);
  if (Array.isArray(task.artifacts)) {
    const inlineItem = task.artifacts.find(value => value && value.type === "video" && typeof value.content_url === "string" && value.content_url.trim().length > 0);
    if (inlineItem) {
      return videoAssetFromValue(transport, (inlineItem.content_url as string).trim(), typeof inlineItem.mime_type === "string" ? inlineItem.mime_type.trim().toLowerCase() || "video/mp4" : "video/mp4");
    }
  }
  if (task.file_id != null && !(typeof task.file_id === "string" && !task.file_id.trim())) {
    if (!taskIdSchema.safeParse(task.file_id).success) malformed("视频文件标识无效");
    const raw = await transport.json(`/v1/files/retrieve?file_id=${encodeURIComponent(task.file_id as string)}`, true) as VideoResponse;
    if (raw?.base_resp?.status_code !== undefined && raw.base_resp.status_code !== 0) {
      const reason = safeReason(typeof raw.base_resp.status_msg === "string" ? raw.base_resp.status_msg : "");
      throw failure(`上游视频生成未成功${reason ? `：${reason}` : ""}`, 400, { upstreamTerminal: true });
    }
    const downloadUrl = [raw?.file?.download_url, raw?.download_url].find((v): v is string => typeof v === "string" && v.trim().length > 0)?.trim();
    return videoAssetFromValue(transport, downloadUrl);
  }
  const generic = findVideoUrl(containers, ["url"]);
  if (generic) return videoAssetFromValue(transport, generic);
  let artifactUrl: string | undefined;
  let artifactMime = "video/mp4";
  let artifactsError: unknown;
  try {
    const raw = await transport.json(`/v1/tasks/${encodeURIComponent(taskId)}/artifacts`, true) as { artifacts?: VideoArtifactEntry[] };
    if (!Array.isArray(raw?.artifacts)) malformed("视频结果格式无效");
    const item = raw.artifacts.find(value => value && value.type === "video" && typeof value.content_url === "string" && value.content_url.trim().length > 0);
    if (!item) malformed("视频结果缺少视频下载地址");
    artifactUrl = (item.content_url as string).trim();
    artifactMime = typeof item.mime_type === "string" ? item.mime_type.trim().toLowerCase() || "video/mp4" : "video/mp4";
  } catch (error) {
    artifactsError = error;
    const info = error as { httpStatus?: number; status?: number; upstreamAuth?: boolean } | undefined;
    const httpStatus = info?.httpStatus ?? info?.status;
    const fallbackAllowed = Boolean(
      transport.isCustom
      && !transport.signal?.aborted
      && !info?.upstreamAuth
      && httpStatus !== 401
      && httpStatus !== 403
      && httpStatus !== 429,
    );
    if (!fallbackAllowed) throw error;
  }
  if (artifactUrl !== undefined) return videoAssetFromValue(transport, artifactUrl, artifactMime);
  const contentPath = `/v1/videos/${encodeURIComponent(taskId)}/content`;
  const request = transport.send(contentPath, true, undefined, undefined, "GET");
  const response = await request.catch(error => {
    if (transport.signal?.aborted) throw error;
    throw artifactsError;
  });
  const mimeType = (response.headers.get("content-type") ?? "").split(";")[0]!.trim().toLowerCase();
  if (mimeType && mimeType !== "application/octet-stream" && !mimeType.startsWith("video/")) {
    await response.body?.cancel().catch(() => {});
    throw artifactsError;
  }
  const bytes = await readVideoBytes(response, transport.outputSizeLimit);
  const header = Buffer.from(bytes.buffer, bytes.byteOffset, Math.min(16, bytes.length));
  let resolvedMime: string;
  if (header.length < 12) throw artifactsError;
  const atom = header.toString("latin1", 4, 8);
  if (mimeType === "video/quicktime" && ["moov", "mdat", "wide"].includes(atom)) {
    resolvedMime = mimeType;
  } else if (atom === "ftyp") {
    const brand = header.toString("latin1", 8, 12);
    if (["avif", "avis", "M4A ", "M4B "].includes(brand)) throw artifactsError;
    resolvedMime = brand === "qt  " ? "video/quicktime" : "video/mp4";
  } else if (header.toString("hex", 0, 4) === "1a45dfa3") {
    resolvedMime = "video/webm";
  } else if (header.toString("latin1", 0, 4) === "OggS") {
    resolvedMime = "video/ogg";
  } else {
    throw artifactsError;
  }
  return [{ mediaType: "video", type: "binary", data: bytes, mimeType: resolvedMime }];
}

function paths(model: CompatModelSpec, endpointStyle?: EndpointStyle) {
  if (endpointStyle !== "official") {
    if (model.videoEndpoint === "video-generation") {
      return { submit: "/v1/video/generations", status: (id: string) => `/v1/video/generations/${encodeURIComponent(id)}`, vendor: "video-generation" };
    }
    return { submit: "/v1/videos", status: (id: string) => `/v1/videos/${encodeURIComponent(id)}`, vendor: "unified" };
  }
  const vendor = resolveModelVendor(videoAdapterId(model.modelId, model.upstreamModelId), model.type, model.protocol, model.vendor);
  if (vendor === "seedance") return { submit: "/api/v3/contents/generations/tasks", status: (id: string) => `/api/v3/contents/generations/tasks/${encodeURIComponent(id)}`, vendor };
  if (vendor === "hailuo") return { submit: "/v1/video_generation", status: (id: string) => `/v1/query/video_generation?task_id=${encodeURIComponent(id)}`, vendor };
  return invalid("当前视频模型不支持官方端口");
}

export async function recoverCompatVideo(transport: CompatHttpTransport, model: CompatModelSpec, taskId: string, endpointStyle?: EndpointStyle): Promise<MediaAsset[]> {
  if (!taskIdSchema.safeParse(taskId).success) invalid("上游视频任务标识无效");
  const path = paths(model, endpointStyle).status(taskId);
  const deadline = Date.now() + 24 * 60 * 60 * 1000;
  let transientFailures = 0;
  while (true) {
    transport.signal?.throwIfAborted();
    try {
      const result = parseVideoResponse(await transport.json(path, true), taskId);
      if (result.complete) return await videoArtifacts(transport, taskId, result.task);
      transientFailures = 0;
    } catch (error) {
      if (!transport.isTransientPollError(error) || ++transientFailures >= 5 || Date.now() >= deadline) throw error;
    }
    if (Date.now() >= deadline) throw failure("视频任务等待结果超时", 503, { recoveryAfter: true });
    await transport.wait();
  }
}

export async function executeCompatVideo(transport: CompatHttpTransport, model: CompatModelSpec, request: VideoRequest, endpointStyle?: EndpointStyle): Promise<MediaAsset[]> {
  assertCompatVideoRequest(model, request);
  const adapter = findVideoChannelAdapter(videoAdapterId(model.modelId, model.upstreamModelId));
  if (adapter && endpointStyle === "official") invalid("该渠道模型仅支持统一视频接口，不能使用厂商原生接口");
  const route = paths(model, endpointStyle);
  const payload = route.vendor === "seedance" ? buildSeedanceArkPayload(request)
    : route.vendor === "hailuo" ? buildHailuoOfficialPayload(request)
      : adapter ? adapter.buildPayload(request) : buildUnifiedVideoPayload(request);
  const result = parseVideoResponse(await transport.json(route.submit, false, payload), undefined, true, endpointStyle === "official");
  await transport.reportTask?.(result.id);
  if (result.complete) return videoArtifacts(transport, result.id, result.task);
  return recoverCompatVideo(transport, model, result.id, endpointStyle);
}
