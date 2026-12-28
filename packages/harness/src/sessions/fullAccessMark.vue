<template>
  <span class="fullAccessMark" role="img" :aria-label="label" :title="label">
    <icon-shield-off :size="14" aria-hidden="true" />
  </span>
</template>

<script setup lang="ts">
// 发起方开着完全访问，没有询问就发出的消息或开始的工作流：图标与颜色同权限按钮的完全访问。
import { IconShieldOff } from "@tabler/icons-vue";

withDefaults(defineProps<{ label?: string }>(), { label: "按完全访问直接发送" });
</script>

<style scoped lang="scss">
.fullAccessMark {
  display: inline-grid;
  flex-shrink: 0;
  color: var(--uiWarningIcon);
}
</style>
