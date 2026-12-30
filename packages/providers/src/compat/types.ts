import type { AudioRequest, ImageRequest, MediaAsset, MediaInput, MusicAsset, MusicRequest, MusicResult, VideoRequest } from "../../types";
import type { MusicModelCapabilities } from "@coda/music";

export type MediaVendorFamily = "seedance" | "hailuo" | "openaiVideo" | "suno" | "minimaxMusic" | "lyria" | "seedAudio" | "openaiSpeech" | "openaiImages";
export type EndpointStyle = "auto" | "unified" | "official";
export type CompatAuthorization = { apiKey: string };
export type CompatAuthContext = { mode: "site"; origin: string; authorize(queryOnly: boolean): Promise<CompatAuthorization> } | { mode: "custom"; baseUrl: string; apiKey: string; endpointStyle?: EndpointStyle; vendor?: MediaVendorFamily };
export type CompatModelSpec = { modelId: string; upstreamModelId?: string; type: "image" | "video" | "audio"; protocol: "openaiImages" | "newApiVideoAsync" | "openaiSpeech" | "newApiMusicAsync"; vendor?: MediaVendorFamily; endpointStyle?: EndpointStyle; adaptiveRequiresInput?: boolean; videoEndpoint?: "video-generation"; imageSizes?: string[]; imageRatios?: string[]; qualities?: string[]; outputFormats?: string[]; maxReferences?: number; supportsMask?: boolean; formats?: string[]; sampleRates?: number[]; mode?: unknown; durationResolutionMap?: { duration: number[]; resolution: string[]; modes?: string[] }[]; ratio?: string[]; strictDurations?: boolean; strictResolutions?: boolean; strictRatios?: boolean; audio?: boolean | "optional"; voices?: { title: string; voice: string }[]; music?: MusicModelCapabilities };
export type CompatMultipartBody = { kind: "multipart"; contentType: string; bytes: Uint8Array<ArrayBuffer> };
export type CompatHttpTransport = { send(path: string, queryOnly: boolean, body?: unknown, requestId?: string, method?: "GET" | "POST" | "DELETE"): Promise<Response>; json(path: string, queryOnly: boolean, body?: unknown, requestId?: string, method?: "GET" | "POST" | "DELETE"): Promise<unknown>; wait(): Promise<void>; isTransientPollError(error: unknown): boolean; reportTask?(taskId: string): Promise<void>; downloadCustom?(pathOrUrl: string): Promise<Response>; customOrigin?: string; signal?: AbortSignal; outputSizeLimit: number; isCustom?: boolean };

export type { AudioRequest, ImageRequest, MediaAsset, MediaInput, MusicAsset, MusicRequest, MusicResult, VideoRequest };
