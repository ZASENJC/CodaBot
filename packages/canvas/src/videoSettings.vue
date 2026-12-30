<template>
  <div v-if="modeItems.length" class="outputField">
    <span class="sectionLabel">生成模式</span>
    <slot name="select" label="视频生成模式" :value="mode" :items="modeItems" :change="setMode">
      <select aria-label="视频模式" :value="mode" @change="setMode(($event.target as HTMLSelectElement).value)">
        <option v-for="item in modeItems" :key="item.value" :value="item.value">{{ item.label }}</option>
      </select>
    </slot>
  </div>
  <div v-if="fields.length" class="outputOptions optionRow">
    <div v-for="field in fields" :key="field.label" class="outputField">
      <span class="sectionLabel">{{ field.label }}</span>
      <slot name="select" :label="field.label" :items="field.items" :value="field.value" :change="field.change">
        <select :aria-label="field.label" :value="field.value" @change="field.change(($event.target as HTMLSelectElement).value)">
          <option v-for="item in field.items" :key="item.value" :value="item.value">{{ item.label }}</option>
        </select>
      </slot>
    </div>
  </div>
  <div v-if="audio === 'optional'" class="audioOption">
    <slot name="audio">
      <label><input type="checkbox" v-model="generateAudio">生成声音</label>
    </slot>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { videoDurations, videoResolutions } from "./video";

const props = defineProps<{
  modes: (string | string[])[];
  entries: { duration: number[]; resolution: string[] }[];
  ratios: string[];
  audio?: boolean | "optional";
  hideSingleMode?: boolean;
  resolutionOrder?: "catalog" | "size";
}>();
const mode = defineModel<string>("mode");
const duration = defineModel<number>("duration");
const resolution = defineModel<string>("resolution");
const ratio = defineModel<string>("ratio");
const generateAudio = defineModel<boolean>("generateAudio");
const modeLabels: Record<string, string> = {
  text: "文生视频", singleImage: "单图参考", startEndRequired: "首尾帧必填", endFrameOptional: "尾帧可选", startFrameOptional: "首帧可选",
};
const modeItems = computed(() => props.hideSingleMode && props.modes.length === 1 ? [] : props.modes.map(item => ({
  value: JSON.stringify(item),
  label: Array.isArray(item) ? "多模态参考" : modeLabels[item] ?? item,
})));
function setMode(value: string) {
  mode.value = value;
}
const fields = computed(() => [
  {
    label: "时长",
    value: String(duration.value ?? ""),
    items: videoDurations(props.entries).map(seconds => ({ label: seconds + " 秒", value: String(seconds) })),
    change: (value: string) => { duration.value = Number(value); },
  },
  {
    label: "分辨率",
    value: resolution.value ?? "",
    items: videoResolutions(props.entries, duration.value, props.resolutionOrder).map(value => ({ label: value, value })),
    change: (value: string) => { resolution.value = value; },
  },
  {
    label: "画幅",
    value: ratio.value ?? "",
    items: props.ratios.length ? [{ label: "默认比例", value: "" }, ...props.ratios.map(value => ({
      label: value === "adaptive" ? "自适应" : value, value,
    }))] : [],
    change: (value: string) => { ratio.value = value || undefined; },
  },
].filter(field => field.items.length));
</script>
