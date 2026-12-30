<template>
  <el-popover v-model:visible="settingsVisible" trigger="click" placement="top-start" width="min(340px, calc(100vw - 24px))" :disabled="disabled" :showArrow="false" :popperStyle="{ padding: '14px' }">
    <template #reference>
      <el-button class="settingsButton" text size="small" :disabled="disabled" :aria-expanded="settingsVisible" aria-label="视频生成设置">
        <span>{{ [resolution, duration ? `${duration}秒` : '', ratio].filter(Boolean).join(' · ') }}</span>
        <component :is="settingsVisible ? IconChevronDown : IconChevronUp" :size="14" aria-hidden="true" />
      </el-button>
    </template>
    <div class="generationSettings nodrag nopan nowheel" @pointerdown.stop @mousedown.stop @dblclick.stop @keydown.stop @wheel.stop>
      <videoSettings v-model:mode="mode" v-model:duration="duration" v-model:resolution="resolution"
        v-model:ratio="ratio" :modes="model?.mode ?? []" :entries="entries" :ratios="ratios" :audio="model?.audio">
        <template #select="{ items, value, label, change }">
          <el-select :modelValue="value" :disabled="disabled" :teleported="false" :ariaLabel="label" @update:modelValue="change">
            <el-option v-for="item in items" :key="item.value" :value="item.value" :label="item.label" />
          </el-select>
        </template>
        <template #audio>
          <span class="sectionLabel">生成音频</span>
          <el-switch v-model="generateAudio" :disabled="disabled" aria-label="生成音频" />
        </template>
      </videoSettings>
    </div>
  </el-popover>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { ElButton, ElPopover, ElSelect, ElOption, ElSwitch } from "element-plus";
import { IconChevronDown, IconChevronUp } from "@tabler/icons-vue";
import videoSettings from "@coda/canvas/videoSettings";
import { modeEntries } from "@coda/canvas/video";
import type { NodeMediaModel } from "@coda/nodes-scaffold/runtime";

const props = defineProps<{ model?: NodeMediaModel; ratios: string[]; disabled?: boolean }>();
const settingsVisible = ref(false);
const duration = defineModel<number | undefined>("duration", { required: true });
const resolution = defineModel<string>("resolution", { required: true });
const ratio = defineModel<string | undefined>("ratio", { default: undefined });
const mode = defineModel<string>("mode", { required: true });
const generateAudio = defineModel<boolean>("generateAudio", { required: true });
const entries = computed(() => props.model ? modeEntries(props.model, mode.value) : []);
</script>

<style scoped lang="scss">
.settingsButton {
  flex-shrink: 0;
  :deep(> span) { gap: var(--uiSpace6); }
}

.generationSettings {
  text-align: left;

  :deep(.sectionLabel) {
    margin-bottom: var(--uiSpace8);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    font-weight: 500;
  }

  :deep(> .outputField) { margin-bottom: var(--uiSpace16); }

  :deep(.outputOptions) {
    display: flex;
    gap: var(--uiSpace12);
    margin-bottom: var(--uiSpace16);
    flex-wrap: wrap;
    .outputField { flex: 1 1 110px; min-width: 0; }
  }

  :deep(.audioOption) {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-top: var(--uiSpace16);
    .sectionLabel { margin: 0; }
  }
}
</style>
