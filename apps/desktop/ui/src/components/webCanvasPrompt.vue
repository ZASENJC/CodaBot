<template>
  <div class="webCanvasPrompt">
    <strong class="canvasName" :title="name">{{ name }}</strong>
    <span>来自 {{ host }}，请确认是你刚才操作的网页。</span>
    <button type="button" class="folderButton" :title="folder ?? undefined" :disabled="choosing" @click="change">
      <icon-folder :size="16" aria-hidden="true" />
      <span>{{ folder ? `存到 ${folder.split(/[\\/]/).filter(Boolean).at(-1) ?? folder}` : "选择保存位置" }}</span>
    </button>
  </div>
</template>

<script setup lang="ts">
import { ref } from "vue";
import { IconFolder } from "@tabler/icons-vue";
import { toast } from "@/components/ui/toast";

// 网页请求打开画布时的确认内容：画布名称、来源网站与保存位置。
const props = defineProps<{ name: string; host: string; directory: string | null; choose: () => Promise<string | null> }>();
const folder = ref(props.directory);
const choosing = ref(false);

async function change() {
  choosing.value = true;
  try { folder.value = await props.choose(); }
  catch (error) { toast.error(error instanceof Error ? error.message : "无法打开文件夹选择器，请重试"); }
  finally { choosing.value = false; }
}
</script>

<style scoped lang="scss">
@use "@coda/ui/interaction" as *;

.webCanvasPrompt {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: var(--uiSpace8);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  text-align: center;
  overflow-wrap: anywhere;

  .canvasName {
    max-width: 100%;
    overflow: hidden;
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBody);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .folderButton {
    @include stateLayer;
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: var(--uiSpace6);
    max-width: 100%;
    height: 32px;
    padding: 0 var(--uiSpace12);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextPrimary);
    font: inherit;
    cursor: pointer;

    svg { flex-shrink: 0; }
    span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    &:focus-visible { outline: none; }
    &:disabled { cursor: default; }
  }
}
</style>
