<template>
  <span class="sessionTitle">
    <launchIcon v-if="kernel" :launch="kernel" :size="size" />
    <button v-if="peer" type="button" class="titleText" :title="hint" :aria-label="`打开会话「${title}」`" @click.stop="slot?.open(peer)">{{ title }}</button>
    <span v-else class="titleText" :title="hint">{{ title }}</span>
  </span>
</template>

<script setup lang="ts">
// 对方会话的内核标志与标题，知道在哪个工程时点标题跳过去。
import { inject } from "vue";
import type { SessionPeer } from "@coda/contracts/harnessSessions";
import launchIcon from "../remote/launchIcon.vue";
import { sessionLinksKey } from "./sessionLinks";

withDefaults(defineProps<{
  title: string;
  kernel?: string;
  peer?: SessionPeer;
  hint?: string;
  size?: number;
}>(), { size: 14 });

const slot = inject(sessionLinksKey, null);
</script>

<style scoped lang="scss">
.sessionTitle {
  display: inline-flex;
  align-items: center;
  gap: inherit;
  min-width: 0;
}

.titleText {
  min-width: 0;
  padding: 0;
  overflow: hidden;
  border: 0;
  background: transparent;
  color: inherit;
  font: inherit;
  text-overflow: ellipsis;
  white-space: nowrap;

  &:is(button) {
    cursor: pointer;

    &:hover {
      color: var(--uiTextPrimary);
      text-decoration: underline;
      text-underline-offset: 3px;
    }

    &:focus-visible {
      outline: none;
      border-radius: var(--uiRadiusXs);
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
    }
  }
}
</style>
