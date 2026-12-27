// 过程提示与计划卡上的操作（本机 `dsh` / `codex` 提供）：失败后重试、放行被自动审核拦下的一步、对计划作决定。
// 不提供时（子代理的过程、远程终端、`agy`）只看不操作。
import type { InjectionKey } from "vue";
import type { AcpNotice, AcpPlanDecision } from "@coda/contracts/harnessAcp";

export interface KernelRowSlot {
  /** 这条提示现在能做的事；没有时为空。 */
  noticeAction(notice: AcpNotice): { label: string; run: () => Promise<unknown> } | undefined;
  /** 这份计划在等主人决定。 */
  planPending(planId: string): boolean;
  /** 返回是否送达；没送达时由提供方提示原因。 */
  decidePlan(planId: string, decision: AcpPlanDecision): Promise<boolean>;
}

export const kernelRowSlotKey: InjectionKey<KernelRowSlot> = Symbol("kernelRowSlot");
