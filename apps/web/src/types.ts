import type { VideoMode } from "@coda/providers/types";
import type { TenantId } from "@coda/identity/types";
import type { MusicModelCapabilities } from "@coda/music/types";

export type Account = { id: string; issuer: string; tenant: TenantId; name: string };
export type Site = { tenant: TenantId; label: string };
export type Kind = "music" | "video";
export type VideoOptions = {
  mode: VideoMode;
  duration: number[];
  resolution: string[];
};
export type Model = {
  modelId: string;
  upstreamModelId: string;
  isPrimary: boolean;
  category: string;
  group: string;
  label: string;
  kind: Kind;
  music?: MusicModelCapabilities;
  options?: VideoOptions[];
  audio?: boolean | "optional";
  ratios?: string[];
  adaptiveRequiresInput?: boolean;
};
export type Parameters = {
  prompt: string;
  modelId: string;
  title?: string;
  style?: string;
  lyrics?: string;
  custom?: boolean;
  instrumental?: boolean;
  variantId?: string;
  videoMode?: string;
  negativeTags?: string;
  vocalGender?: "m" | "f";
  duration?: number;
  resolution?: string;
  ratio?: string;
  generateAudio?: boolean;
};
export type Submission = {
  requestId: string;
  kind: Kind;
  params: Parameters;
  images?: string[];
};
export type Task = {
  requestId: string;
  state: "running" | "done" | "failed" | "unknown";
  message?: string;
  count?: number;
  missing?: boolean;
};
