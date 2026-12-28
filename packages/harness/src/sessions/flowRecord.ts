import { computed, inject } from "vue";
import { kernelLabels } from "@coda/contracts/harnessKernels";
import type { AcpToolCall } from "@coda/contracts/harnessAcp";
import type { SessionPeer, SessionStep, SessionStepStatus } from "@coda/contracts/harnessSessions";
import { flowCallOf, type FlowCall } from "../rows/toolMeta";
import { isStepBusy, stepPeer, stepWords } from "./flowSteps";
import { flowCallsKey, ledFlow, sessionKernel, sessionLinksKey } from "./sessionLinks";

// 会话里的一次工作流安排（工具调用）说的是哪个工作流、各步怎样了。最近一个工作流取实时状态；
// 更早的查不到了，用会话里最后一次安排的结果，那时还没做完的不会再有结果。

/** 主会话在工具参数里写的一步。 */
type PlannedStep = Pick<SessionStep, "id" | "title" | "model" | "source" | "effort" | "readOnly"> & {
  task?: string;
  /** 省略时与主会话相同。 */
  kernel?: SessionPeer["kernel"];
  /** 借用的会话；没有时新开子会话。 */
  session?: string;
  later: boolean;
};

const text = (value: unknown) => (typeof value === "string" && value.trim() ? value : undefined);
const records = (value: unknown) => (Array.isArray(value) ? value.filter((item): item is Record<string, unknown> => Boolean(item) && typeof item === "object") : []);
const kernelNamed = (value: unknown) => (typeof value === "string" && value in kernelLabels ? (value as SessionPeer["kernel"]) : undefined);

/** 一次安排里新列出的步骤：开始时的全部，或中途加的。 */
export const plannedSteps = ({ starts, args }: FlowCall): PlannedStep[] => records(starts ? args.steps : args.add).map(step => ({
  id: text(step.id) ?? "",
  title: text(step.title) ?? text(step.id) ?? "",
  task: text(step.task),
  kernel: kernelNamed(step.kernel),
  model: text(step.model),
  source: text(step.source),
  effort: text(step.effort),
  session: text(step.session),
  readOnly: step.readOnly === true,
  later: step.later === true,
}));

/** 一次安排里再派的步骤：退回重做，或开始先前留着的。 */
export const sentSteps = ({ args }: FlowCall) => records(args.send).map(step => ({ id: text(step.step) ?? "", message: text(step.message) }));

/** 工具结果里各步那时的情况。 */
const reachedSteps = (result: FlowCall["result"] | undefined) => new Map(records(result?.steps).map(step => [
  text(step.id) ?? "",
  {
    status: typeof step.status === "string" && step.status in stepWords ? (step.status as SessionStepStatus) : undefined,
    session: text(step.session),
    model: text(step.model),
    source: text(step.source),
  },
]));

export function useFlowRecord(tool: () => AcpToolCall, directory: () => string | undefined) {
  const slot = inject(sessionLinksKey, null);
  const callsOf = inject(flowCallsKey, null);

  const call = computed(() => flowCallOf(tool()));
  // 还没有结果时说的是正在进行的那个；刚要开始的还没有编号
  const flowId = computed(() => text(call.value?.result?.flowId) ?? (call.value?.starts ? undefined : ledFlow(slot?.links.value)?.id));
  const flow = computed(() => {
    const latest = slot?.links.value?.flow;
    return latest && latest.id === flowId.value ? latest : undefined;
  });
  /** 对这个工作流先后做过的安排，旧到新。 */
  const calls = computed(() => {
    const known = flowId.value ? callsOf?.(flowId.value) ?? [] : [];
    return call.value && !known.some(({ id }) => id === call.value!.id) ? [...known, call.value] : known;
  });
  const planned = computed(() => calls.value.flatMap(plannedSteps));

  const past = computed<SessionStep[]>(() => {
    const reached = reachedSteps(calls.value.findLast(({ result }) => reachedSteps(result).size)?.result);
    const over = Boolean(flowId.value && slot?.links.value);
    return planned.value.map(({ id, title, effort, readOnly, later, ...step }) => {
      const { status = later ? "later" : "queued", session, model, source } = reached.get(id) ?? {};
      const key = step.session ?? session ?? "";
      const kernel = step.kernel ?? sessionKernel(key) ?? sessionKernel(slot?.links.value?.key ?? "") ?? "codex";
      const own = !step.session;
      const home = directory();
      return {
        id, title, effort, readOnly, kernel, own,
        status: over && (status === "queued" || isStepBusy({ status })) ? "interrupted" : status,
        model: model ?? step.model,
        source: source ?? step.source,
        // 借来的会话不一定在这个工程里
        peer: own && key && home ? { key, kernel, title, directory: home, project: "" } : undefined,
        returned: 0, checks: 0, files: 0, tokens: 0,
      };
    });
  });
  const steps = computed(() => flow.value?.steps ?? past.value);
  /** 能过去看的会话。 */
  const peerOf = (step: SessionStep) => (flow.value ? stepPeer(step) : step.status === "later" ? undefined : step.peer);

  return { call, calls, flow, planned, steps, peerOf, open: (peer: SessionPeer) => slot?.open(peer) };
}
