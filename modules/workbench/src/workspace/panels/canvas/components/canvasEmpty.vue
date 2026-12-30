<template>
  <canvasEmpty :actions="actions" @create="emit('create', $event)" />
</template>

<script setup lang="ts">
import { computed } from "vue";
import canvasEmpty from "@coda/canvas/canvasEmpty";
import { getNodeIcon } from "../loadNodeComponent";

const props = defineProps<{ availableNodes: { type: string }[] }>();
const emit = defineEmits<{ create: [type: string] }>();
const actions = computed(() => [
  { type: "remote-imageGenerationNode", label: "图片生成" },
  { type: "remote-videoGenerationNode", label: "视频生成" },
  { type: "remote-audioGenerationNode", label: "音频生成" },
].map(item => ({
  ...item,
  icon: getNodeIcon(item.type) ?? undefined,
  disabled: !props.availableNodes.some(node => node.type === item.type),
})));

</script>
