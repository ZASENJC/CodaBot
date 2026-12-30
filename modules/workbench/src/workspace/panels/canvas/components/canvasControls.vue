<template>
  <canvasControls ref="tools" :controller="controller" :binding="binding" :arrange="arrangeCanvas"
    :fallbackWidth="pane?.size().width" :batchHistory="batchHistory"
    v-model:snapEnabled="snapEnabled" v-model:showEdges="showEdges" @error="ElMessage.error($event)" />
</template>

<script setup lang="ts">
import { computed, ref } from "vue";
import { ElMessage } from "element-plus";
import canvasControls from "@coda/canvas/canvasControls";
import { arrangeCanvas } from "@coda/canvas/arrangeCanvas";
import type { CanvasController } from "@coda/canvas/host";
import { useHost } from "../../../../host";

const props = defineProps<{
  controller: CanvasController;
  canvasId: string;
  directory: string | undefined;
  batchHistory: (action: () => Promise<void>) => Promise<void>;
}>();
const snapEnabled = defineModel<boolean>("snapEnabled", { required: true });
const showEdges = defineModel<boolean>("showEdges", { required: true });
const { pane } = useHost();
const tools = ref<InstanceType<typeof canvasControls>>();
const binding = computed(() => props.directory && props.canvasId ? JSON.stringify([props.directory, props.canvasId]) : "");
defineExpose({ arrangeNodes: () => tools.value?.arrangeNodes() });
</script>
