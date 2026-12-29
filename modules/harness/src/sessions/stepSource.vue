<template>
  <span class="stepSource" :title="`工作流步骤 · ${stepOrigin(step)}`">
    <icon-git-branch class="sourceIcon" :size="16" aria-hidden="true" />
    <sessionTitle :title="step.title" :kernel="step.kernel" :peer="peer" />
  </span>
</template>

<script setup lang="ts">
// 授权卡与提问卡上写明来自工作流的哪一步，给了会话时点标题过去。
import { IconGitBranch } from "@tabler/icons-vue";
import type { SessionPeer, SessionStep } from "@coda/contracts/harnessSessions";
import { stepOrigin } from "./flowSteps";
import sessionTitle from "./sessionTitle.vue";

defineProps<{ step: SessionStep; peer?: SessionPeer }>();
</script>

<style scoped lang="scss">
.stepSource {
  display: flex;
  align-items: center;
  gap: var(--uiSpace8);
  min-width: 0;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);

  .sourceIcon {
    flex-shrink: 0;
    color: var(--uiTextTertiary);
  }
}
</style>
