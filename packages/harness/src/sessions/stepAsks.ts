import { computed, inject, watch, type ComputedRef } from "vue";
import type { AcpSessionDetail } from "@coda/contracts/harnessAcp";
import type { SessionPeer, SessionStep } from "@coda/contracts/harnessSessions";
import type { AcpSessionStore } from "../acp/acpSession";
import { isStepBusy } from "./flowSteps";
import { ledFlow, sessionLinksKey, stepSessionKey } from "./sessionLinks";

/** 工作流里在等主人处理的一步：本机会话的授权与提问在主会话里就地作答，远端的只能过去处理。 */
export type StepAsk = {
  step: SessionStep;
  peer: SessionPeer;
  local?: { store: AcpSessionStore; detail: AcpSessionDetail };
};

/** 当前会话主持的工作流里，在等主人处理的步骤。 */
export function useStepAsks(): ComputedRef<StepAsk[]> {
  const slot = inject(sessionLinksKey, null);
  const sessionOf = inject(stepSessionKey, null);

  // 子会话做完了也看着：它的后台子代理可能随后才来要授权。借来的会话主人可能另有用途，只在做这一步时看。
  const watched = computed(() => (ledFlow(slot?.links.value)?.steps ?? []).flatMap(step => {
    const session = (isStepBusy(step) || (step.own && step.startedAt)) && step.peer && sessionOf?.(step.peer);
    return session ? [{ step, peer: step.peer!, session }] : [];
  }));

  // 这些会话主人不一定点开过，没载入就收不到它们的授权与提问。
  watch(() => watched.value.filter(({ step }) => step.status !== "passed").map(({ peer }) => peer.key), (keys, known = []) => {
    for (const { step, peer, session } of watched.value) {
      if (!("store" in session) || !keys.includes(peer.key) || known.includes(peer.key)) continue;
      const { store, sessionId } = session;
      // 没载入过的多半也没见到这一轮的开头：记下它在给工作流做事，做完不当成回复来提醒。
      store.follow(peer.directory, sessionId, isStepBusy(step) && !store.openSessions[sessionId]);
      store.prefetchSession(peer.directory, sessionId, { quiet: true });
    }
  }, { immediate: true });

  return computed(() => watched.value.flatMap(({ step, peer, session }): StepAsk[] => {
    if (!("store" in session)) return session.waiting ? [{ step, peer }] : [];
    const detail = session.store.openSessions[session.sessionId];
    return detail?.pendingPermissions.length || detail?.pendingElicitations.length ? [{ step, peer, local: { store: session.store, detail } }] : [];
  }));
}
