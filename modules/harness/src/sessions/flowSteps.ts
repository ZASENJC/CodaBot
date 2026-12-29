import { h, type FunctionalComponent } from "vue";
import type { AgentSubAgent } from "@coda/contracts/agent/types";
import { kernelLabels } from "@coda/contracts/harnessKernels";
import type { SessionFlow, SessionStep, SessionStepStatus } from "@coda/contracts/harnessSessions";
import launchIcon from "../remote/launchIcon.vue";
import { firstLine } from "../rows/toolMeta";

// 工作流里一步的状态与说明（harnessSessionToolkitDesign §7）：输入框上方的胶囊、会话里的小块与左栏用同一套说法。

export const stepWords: Record<SessionStepStatus, string> = {
  later: "还没开始",
  queued: "排队",
  running: "进行中",
  checking: "正在检查",
  review: "等审核",
  passed: "已通过",
  interrupted: "没有做完",
};

export const checkWords: Record<NonNullable<SessionStep["checked"]>, string> = { passed: "检查通过", failed: "检查没有通过", skipped: "检查没有运行" };

export const isStepBusy = ({ status }: Pick<SessionStep, "status">) => status === "running" || status === "checking";

/** 能过去看的会话。子会话在计划成立时就开好了，还没派过活的里面是空的，不给；借来的会话本来就有内容。 */
export const stepPeer = ({ own, peer, startedAt }: SessionStep) => (own && !startedAt ? undefined : peer);

/** 模型和它的来源。 */
export const stepModel = ({ model, source }: Pick<SessionStep, "model" | "source">) => [model, source].filter(Boolean).join(" · ");

/** 内核、模型与思考强度；只读的写明。 */
export const stepOrigin = ({ kernel, effort, readOnly, ...step }: Pick<SessionStep, "kernel" | "model" | "source" | "effort"> & { readOnly?: boolean }) =>
  [kernelLabels[kernel], stepModel(step), effort, readOnly && "只读"].filter(Boolean).join(" · ");

/** 状态之外要说的一句：在等什么、为什么没做完、在跑哪条检查，或结论的开头。 */
export function stepNote({ status, reason, check, excerpt }: SessionStep): string {
  if (status === "queued" || status === "interrupted") return reason ?? "";
  if (status === "checking") return check ?? "";
  return status === "review" || status === "passed" ? firstLine(excerpt ?? "") : "";
}

/** 左栏状态点的颜色同胶囊：做完等审核的与还没轮到的都是灰的。 */
const railStatus: Record<SessionStepStatus, AgentSubAgent["status"]> = {
  later: "cancelled", queued: "cancelled", running: "running", checking: "running", review: "cancelled", passed: "completed", interrupted: "limited",
};
/** 工作流代开的子会话，列在左栏主会话那一行下面。 */
export const railRows = ({ main, steps }: SessionFlow): AgentSubAgent[] => steps.flatMap(step => {
  const peer = step.own && stepPeer(step);
  if (!peer) return [];
  return [{ file: peer.key, parentFile: main.key, name: step.title, task: `${step.title} · ${stepWords[step.status]}\n${stepOrigin(step)}`, status: railStatus[step.status] }];
});

const marks = new Map<string, FunctionalComponent>();
/** 内核标志，做成不带参数的组件给宿主的小块用；同一个内核始终是同一个。 */
export function kernelMark(kernel: string): FunctionalComponent {
  const known = marks.get(kernel);
  if (known) return known;
  const mark: FunctionalComponent<{ size?: number }> = ({ size }) => h(launchIcon, { launch: kernel, size });
  mark.props = ["size"];
  marks.set(kernel, mark);
  return mark;
}
