<template>
  <div class="mediaToolbar" role="toolbar" aria-label="素材操作">
    <slot />
    <a v-if="url" class="mediaAction" :href="url" :download="name ?? ''" :aria-busy="downloading"
      :aria-disabled="downloading" :title="downloading ? '正在保存…' : '下载'" aria-label="下载"
      @downloadstate="downloadState" @click.stop="downloading && $event.preventDefault()">
      <icon-loader2 v-if="downloading" class="spinner" :size="16" />
      <icon-download v-else :size="16" />
    </a>
    <button v-else type="button" class="mediaAction" disabled aria-label="下载" title="下载"><icon-download :size="16" /></button>
    <button v-if="fullscreenVisible" type="button" class="mediaAction" :disabled="!url"
      title="全屏" aria-label="全屏" @click.stop="emit('fullscreen')"><icon-maximize :size="16" /></button>
  </div>
</template>

<script setup lang="ts">
import { ref } from "vue";
import { IconDownload, IconLoader2, IconMaximize } from "@tabler/icons-vue";

defineProps<{ url?: string; name?: string; fullscreenVisible?: boolean }>();
const emit = defineEmits<{ fullscreen: [] }>();
const downloading = ref(false);
function downloadState(event: Event) {
  downloading.value = (event as CustomEvent<boolean>).detail === true;
}
</script>

<style scoped lang="scss">
.mediaToolbar {
  display: flex;
  align-items: center;
  gap: var(--uiSpace2);
  width: max-content;
  max-width: 100%;
  padding: 4px;
  border-radius: var(--uiRadiusMd);
  background: var(--uiMaterialGlass);
  backdrop-filter: blur(16px) saturate(140%);
  box-shadow: var(--uiShadowFloat);
  :deep(.el-button), .mediaAction {
    width: auto;
    min-width: 32px;
    height: 32px;
    margin: 0;
    padding: 0 8px;
    border-radius: var(--uiRadiusFull);
    text-decoration: none;
  }
  .mediaAction {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border: none;
    background: transparent;
    color: var(--uiTextPrimary);
    cursor: pointer;
    &:disabled, &[aria-disabled=true] { cursor: default; color: var(--uiTextDisabled); }
    &:hover:not(:disabled), &:focus-visible { background: var(--uiFillDefault); }
  }
  @media (prefers-reduced-motion: no-preference) {
    .spinner { animation: spin 1s linear infinite; }
  }
}
@keyframes spin { to { transform: rotate(360deg); } }
</style>
