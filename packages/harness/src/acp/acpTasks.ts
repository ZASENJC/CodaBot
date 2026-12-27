// 本机 `dsh` / `codex` 自己开的子代理与后台任务（`session.tasks`）：换成消息流小块、任务条与详情共用的形状。
import { onScopeDispose, ref, watch, type Ref } from "vue";
import type { AcpTask } from "@coda/contracts/harnessAcp";
import { formatSeconds, formatTokens, localElapsed } from "../rows/toolMeta";
import type { SubagentTask } from "../rows/subagentSlot";

export function isTaskOpen({ status }: AcpTask): boolean {
  return status === "running" || status === "waiting";
}

export function taskTitle(task: AcpTask): string {
  return task.title || task.name || (task.kind === "agent" ? "子代理" : "后台任务");
}

/** 用时：进行中的算到 `now`，精确到秒。 */
export function taskElapsed(task: AcpTask, now: number): string | undefined {
  const { startedAt, endedAt } = task;
  if (!startedAt) return undefined;
  if (isTaskOpen(task)) return localElapsed(`${Math.max(0, Math.floor((now - startedAt) / 1000))}s`);
  return endedAt && endedAt > startedAt ? formatSeconds(endedAt - startedAt) : undefined;
}

export function rowTask(task: AcpTask, now: number): SubagentTask {
  return {
    kind: task.kind === "agent" ? "subagent" : "background",
    status: task.status,
    title: taskTitle(task),
    subagentType: task.name,
    activity: task.activity,
    elapsed: taskElapsed(task, now),
    result: task.result,
    usage: { tokens: task.tokens, toolUses: task.toolUses },
  };
}

/** 名字、模型、步数、用量与用时，按显示顺序。 */
export function taskMeta(task: AcpTask, now: number, modelName: (id: string) => string): string[] {
  return [
    task.name !== taskTitle(task) && task.name,
    task.model && modelName(task.model),
    task.toolUses && `${task.toolUses} 步`,
    task.tokens && `${formatTokens(task.tokens)} tokens`,
    taskElapsed(task, now),
  ].filter((item): item is string => Boolean(item));
}

/** 有任务在跑时每秒走一格的时钟。 */
export function useTaskClock(active: () => boolean): Readonly<Ref<number>> {
  const now = ref(Date.now());
  let timer: ReturnType<typeof setInterval> | undefined;
  watch(active, running => {
    clearInterval(timer);
    now.value = Date.now();
    if (running) timer = setInterval(() => { now.value = Date.now(); }, 1000);
  }, { immediate: true });
  onScopeDispose(() => clearInterval(timer));
  return now;
}
