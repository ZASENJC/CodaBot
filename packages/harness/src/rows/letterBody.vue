<template>
  <div class="letterBody" :class="{ full: notice.kind === 'warning', plain: !messageMarkdown }" role="group" aria-label="子代理的来信" tabindex="0">
    <component :is="messageMarkdown" v-if="messageMarkdown" :content="notice.detail ?? ''" :streaming="false" :directory="directory" :remoteImages="false" :localFiles="!remoteFiles" />
    <template v-else>{{ notice.detail }}</template>
  </div>
</template>

<script setup lang="ts">
// 子代理来信的正文，样子与子代理小块点开后的结果一致。
import { useHost } from "../host";
import type { RowNotice } from "./toolMeta";

defineProps<{
  notice: RowNotice;
  directory?: string;
  remoteFiles?: boolean;
}>();

const { components: { messageMarkdown } } = useHost();
</script>

<style scoped lang="scss">
.letterBody {
  min-width: 0;
  max-height: min(52vh, 480px);
  padding: var(--uiSpace12);
  overflow: auto;
  overscroll-behavior: contain;
  border-radius: var(--uiRadiusControl);
  background: var(--uiFillSubtle);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  overflow-wrap: anywhere;

  &.plain { white-space: pre-wrap; }

  // 带警告的来信不截短。
  &.full { max-height: none; }

  &:focus-visible {
    outline: none;
    background: var(--uiFillDefault);
  }
}
</style>
