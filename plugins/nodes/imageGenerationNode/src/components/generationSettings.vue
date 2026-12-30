<template>
  <el-popover v-model:visible="settingsVisible" trigger="click" placement="top-start" width="min(340px, calc(100vw - 24px))" :disabled="disabled || (!sizes.length && !ratios.length)" :showArrow="false" :popperStyle="{ padding: '14px' }">
    <template #reference>
      <el-button class="settingsButton" text size="small" :disabled="disabled || (!sizes.length && !ratios.length)" :aria-expanded="settingsVisible" aria-label="图片生成设置">
        <span v-if="ratios.length" class="ratioShape" :style="ratioShape(ratio)" aria-hidden="true" />
        <span>{{ [...(ratio ? [ratio] : []), ...(size ? [size] : []), '1张'].join(' · ') }}</span>
        <component :is="settingsVisible ? IconChevronDown : IconChevronUp" :size="14" aria-hidden="true" />
      </el-button>
    </template>
    <div class="generationSettings nodrag nopan nowheel" @pointerdown.stop @mousedown.stop @dblclick.stop @keydown.stop @wheel.stop>
      <imageSettings v-model:size="size" v-model:ratio="ratio" :sizes="sizes" :ratios="ratios" :disabled="disabled" />
    </div>
  </el-popover>
</template>

<script setup lang="ts">
import { ref } from "vue";
import { ElButton, ElPopover } from "element-plus";
import { IconChevronDown, IconChevronUp } from "@tabler/icons-vue";
import imageSettings from "@coda/canvas/imageSettings";
import { ratioShape } from "@coda/canvas/image";

defineProps<{ sizes: string[]; ratios: string[]; disabled?: boolean }>();
const settingsVisible = ref(false);
const size = defineModel<string>("size", { required: true });
const ratio = defineModel<string>("ratio", { required: true });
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

.generationSettings { text-align: left; }
</style>
