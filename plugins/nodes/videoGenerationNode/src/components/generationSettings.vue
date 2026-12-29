<template>
  <el-popover v-model:visible="settingsVisible" trigger="click" placement="top-start" width="min(340px, calc(100vw - 24px))" :disabled="disabled" :showArrow="false" :popperStyle="{ padding: '14px' }">
    <template #reference>
      <el-button class="settingsButton" text size="small" :disabled="disabled" :aria-expanded="settingsVisible" aria-label="视频生成设置">
        <span>{{ [resolution, duration ? `${duration}秒` : '', ratio].filter(Boolean).join(' · ') }}</span>
        <component :is="settingsVisible ? IconChevronDown : IconChevronUp" :size="14" aria-hidden="true" />
      </el-button>
    </template>
    <div class="generationSettings nodrag nopan nowheel" @pointerdown.stop @mousedown.stop @dblclick.stop @keydown.stop @wheel.stop>
      <div v-if="modes.length" class="sectionLabel">生成模式</div>
      <el-select v-if="modes.length" v-model="mode" :disabled="disabled" :teleported="false" aria-label="视频生成模式">
        <el-option v-for="item in modes" :key="item.value" :value="item.value" :label="item.label" />
      </el-select>
      <div v-if="durations.length || resolutions.length" class="outputOptions">
        <div v-if="durations.length" class="outputField">
          <div class="sectionLabel">时长</div>
          <el-select v-model="duration" :disabled="disabled" :teleported="false" aria-label="视频时长">
            <el-option v-for="item in durations" :key="item" :value="item" :label="`${item}秒`" />
          </el-select>
        </div>
        <div v-if="resolutions.length" class="outputField">
          <div class="sectionLabel">分辨率</div>
          <el-select v-model="resolution" :disabled="disabled" :teleported="false" aria-label="视频分辨率">
            <el-option v-for="item in resolutions" :key="item" :value="item" :label="item" />
          </el-select>
        </div>
      </div>
      <template v-if="ratios.length">
        <div class="sectionLabel">画面比例</div>
        <el-select v-model="ratioValue" :disabled="disabled" :teleported="false" aria-label="视频画面比例">
          <el-option value="" label="默认" />
          <el-option v-for="item in ratios" :key="item" :value="item" :label="item" />
        </el-select>
      </template>
      <div v-if="model?.audio === 'optional'" class="audioOption">
        <span class="sectionLabel">生成音频</span>
        <el-switch v-model="generateAudio" :disabled="disabled" aria-label="生成音频" />
      </div>
    </div>
  </el-popover>
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { ElButton, ElPopover, ElSelect, ElOption, ElSwitch } from "element-plus";
import { IconChevronDown, IconChevronUp } from "@tabler/icons-vue";
import type { NodeMediaModel } from "@coda/nodes-scaffold/runtime";

const props = defineProps<{ model?: NodeMediaModel; disabled?: boolean }>();
const settingsVisible = ref(false);
const duration = defineModel<number | undefined>("duration", { required: true });
const resolution = defineModel<string>("resolution", { required: true });
const ratio = defineModel<string | undefined>("ratio", { default: undefined });
const mode = defineModel<string>("mode", { required: true });
const generateAudio = defineModel<boolean>("generateAudio", { required: true });
const modeLabels: Record<string, string> = {
  text: "文生视频", singleImage: "单图参考", startEndRequired: "首尾帧必填", endFrameOptional: "尾帧可选", startFrameOptional: "首帧可选",
};
const modes = computed(() => (props.model?.mode ?? []).map(item => ({
  value: JSON.stringify(item),
  label: Array.isArray(item) ? "混合参考" : modeLabels[item] ?? item,
})));
const mappings = computed(() => (props.model?.durationResolutionMap ?? []).filter(item => !item.modes || item.modes.some(value => JSON.stringify(value) === mode.value)));
const durations = computed(() => [...new Set(mappings.value.flatMap(item => item.duration))].sort((a, b) => a - b));
const resolutions = computed(() => resolutionsFor(duration.value));
const ratios = computed(() => props.model?.ratio ?? props.model?.imageRatios ?? []);
const ratioValue = computed<string>({
  get: () => ratio.value ?? "",
  set: (value) => { ratio.value = value || undefined; },
});

function resolutionRank(value: string) {
  const trimmed = value.trim().toLowerCase();
  const kMatch = trimmed.match(/^(\d+(?:\.\d+)?)k$/);
  if (kMatch) {
    const k = Number.parseFloat(kMatch[1]!);
    if (k === 2) return 1440;
    if (k === 4) return 2160;
    if (k === 8) return 4320;
    return k * 540;
  }
  const pMatch = trimmed.match(/^(\d+(?:\.\d+)?)p$/);
  if (pMatch) return Number.parseFloat(pMatch[1]!);
  return Number.parseFloat(trimmed) || Infinity;
}

function resolutionsFor(value: number | undefined) {
  return [...new Set(mappings.value.filter(item => value !== undefined && item.duration.includes(value)).flatMap(item => item.resolution))]
    .sort((left, right) => resolutionRank(left) - resolutionRank(right));
}

</script>

<style scoped lang="scss">
.ratioShape {
  display: inline-block;
  flex-shrink: 0;
  border: 1px solid currentColor;
  border-radius: 2px;
  box-sizing: border-box;
}

.settingsButton {
  flex-shrink: 0;
  :deep(> span) { gap: var(--uiSpace6); }
}

.generationSettings {
  text-align: left;

  .sectionLabel {
    margin-bottom: var(--uiSpace8);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    font-weight: 500;
  }

  > .el-select { margin-bottom: var(--uiSpace16); }

  .outputOptions {
    display: flex;
    gap: var(--uiSpace12);
    margin-bottom: var(--uiSpace16);
    .outputField { flex: 1; min-width: 0; }
  }

  .audioOption {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-top: var(--uiSpace16);
    .sectionLabel { margin: 0; }
  }
}
</style>
