<template>
  <div class="letterBody" :class="{ full: notice.kind === 'warning', plain: !messageMarkdown }" :data-foreign-files="foreign || undefined" role="group" :aria-label="label" tabindex="0">
    <component :is="messageMarkdown" v-if="messageMarkdown" :content="notice.detail ?? ''" :streaming="false" :directory="directory" :remoteImages="false" :localFiles="!remoteFiles && !foreign" />
    <template v-else>{{ notice.detail }}</template>
  </div>
</template>

<script setup lang="ts">
// 子代理与其他会话来信的正文，样子与子代理小块点开后的结果一致。
import { useHost } from "../host";
import type { RowNotice } from "./toolMeta";

withDefaults(defineProps<{
  notice: Partial<Pick<RowNotice, "kind" | "detail">>;
  directory?: string;
  remoteFiles?: boolean;
  /** 写的人不在这个会话所在的主机上：里面的路径只显示文字，不去读、也不能点开。 */
  foreign?: boolean;
  label?: string;
}>(), { label: "子代理的来信" });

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
