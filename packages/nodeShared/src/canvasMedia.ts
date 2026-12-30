import { createMediaClient } from "@coda/canvas/mediaHost";
import type { MusicGenerationRequest } from "@coda/media/types";
import type { NodeAudioRequest, NodeVideoRequest, useNodeAi } from "@coda/nodes-scaffold/nodeAi";
import type { PendingMediaTask } from "./usePendingMediaTask";

type NodeAi = ReturnType<typeof useNodeAi>;
type MusicTask = Pick<PendingMediaTask, "directory" | "requestId">;

export function videoClient(ai: NodeAi) {
  return createMediaClient({
    listModels: ai.getMediaModels,
    submit: (task: PendingMediaTask, input: Omit<NodeVideoRequest, "directory">, signal) =>
      ai.generateVideo({ ...input, directory: task.directory }, signal, task.requestId),
    resume: (task: PendingMediaTask, signal) => ai.resumeMedia("video", task, signal),
  });
}

export function speechClient(ai: NodeAi) {
  return createMediaClient({
    listModels: ai.getMediaModels,
    submit: (task: PendingMediaTask, input: Omit<NodeAudioRequest, "directory">, signal) =>
      ai.generateAudio({ ...input, directory: task.directory }, signal, task.requestId),
    resume: (task: PendingMediaTask, signal) => ai.resumeMedia("audio", task, signal),
  });
}

export function musicClient(ai: NodeAi) {
  return createMediaClient({
    listModels: ai.getMediaModels,
    submit: (task: MusicTask, input: MusicGenerationRequest["input"], signal) =>
      ai.generateMusic(task.directory, { kind: "music", input, requestId: task.requestId }, signal),
    resume: (task: MusicTask, signal) => ai.recoverMusic(task.directory, task.requestId, signal),
  });
}
