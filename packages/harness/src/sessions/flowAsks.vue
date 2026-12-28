<template>
  <div v-if="asks.length" class="flowAsks">
    <template v-for="{ step, peer, local } in asks" :key="step.id">
      <template v-if="local">
        <acpPermissionCard
          v-for="perm in local.detail.pendingPermissions"
          :key="perm.requestId"
          :perm="perm"
          :vendor="local.store.vendor"
          :vendorLabel="local.store.label"
          :directory="local.detail.directory"
          :sessionDirectory="local.detail.directory"
          @answer="answer(local.store, local.detail.sessionId, perm, $event)">
          <template #source><stepSource :step="step" :peer="peer" /></template>
        </acpPermissionCard>
        <acpQuestionCard
          v-for="elicit in local.detail.pendingElicitations.filter(item => !item.planId)"
          :key="elicit.requestId"
          data-quote-skip="1"
          :elicit="elicit"
          :vendorLabel="local.store.label"
          :reply="(action, content) => reply(local.store, local.detail.sessionId, elicit.requestId, action, content)">
          <template #source><stepSource :step="step" :peer="peer" /></template>
        </acpQuestionCard>
      </template>
      <button v-if="!local || local.detail.pendingElicitations.some(item => item.planId)" type="button" class="stepWaits" data-quote-skip="1" :aria-label="`步骤「${step.title}」在等你处理，打开这个会话`" title="打开这个会话" @click="slot?.open(peer)">
        <stepSource :step="step" />
        <span class="waitWord">在等你处理</span>
        <icon-arrow-up-right class="waitGo" :size="16" aria-hidden="true" />
      </button>
    </template>
  </div>
</template>

<script setup lang="ts">
// 主会话里，工作流各步等主人处理的授权与提问：卡片与会话自己的是同一份，多一行写明来自哪一步，就地作答。
// 远端会话的，和要对着计划决定的，只能过去处理，写一行带跳转（harnessSessionToolkitDesign §7）。
import { inject } from "vue";
import { IconArrowUpRight } from "@tabler/icons-vue";
import type { AcpPermissionRequest } from "@coda/contracts/harnessAcp";
import acpPermissionCard from "../acp/acpPermissionCard.vue";
import acpQuestionCard from "../acp/acpQuestionCard.vue";
import type { AcpSessionStore } from "../acp/acpSession";
import { sessionLinksKey } from "./sessionLinks";
import type { StepAsk } from "./stepAsks";
import stepSource from "./stepSource.vue";

defineProps<{
  asks: readonly StepAsk[];
  /** 与会话自己的授权卡、提问卡共用一处防连点。 */
  answer: (store: AcpSessionStore, sessionId: string, perm: AcpPermissionRequest, optionId?: string) => void;
  reply: (store: AcpSessionStore, sessionId: string, requestId: string, action: "accept" | "decline", content?: Record<string, unknown>) => Promise<unknown>;
}>();
const slot = inject(sessionLinksKey, null);
</script>

<style scoped lang="scss">
// 上面是最后一条消息的时间与按钮，它们占着列表的间距，这里另留一点。
.flowAsks {
  display: flex;
  flex-direction: column;
  gap: var(--rowGap);
  min-width: 0;
  margin-top: var(--uiSpace8);
}

// 与授权卡同一块底板，整块可点。
.stepWaits {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  min-width: 0;
  padding: var(--uiSpace12);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font: inherit;
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  text-align: left;
  cursor: pointer;

  &:hover { background: var(--uiFillDefault); }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
  }

  .waitWord {
    flex-shrink: 0;
    color: var(--uiWarningText);
  }

  .waitGo {
    flex-shrink: 0;
    margin-left: auto;
    color: var(--uiTextTertiary);
  }
}
</style>
