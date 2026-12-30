<template>
  <div class="generationForm nodrag nowheel">
    <select v-if="account" aria-label="生成模型" :value="choice?.modelId || ''" :disabled="!choices.length || running"
      @change="selectModel(($event.target as HTMLSelectElement).value)">
      <option value="" disabled>{{ modelHint }}</option>
      <optgroup v-for="group in groups" :key="group.id" :label="group.label">
        <option v-for="item in group.models" :key="item.modelId" :value="item.modelId">{{ item.label }}</option>
      </optgroup>
    </select>
    <div v-if="sourceNames.length" class="sourceNames">{{ sourceNames.join(" · ") }}</div>
    <fieldset :disabled="running">
      <musicEditor v-if="music" compact :draft="params" :music="caps" operation="generate" :fields="fields"
        :mode="custom ? 'custom' : 'simple'" :disabled="running" @update:mode="params.custom = $event === 'custom'" />
      <label v-else>
        画面描述
        <textarea v-model="params.prompt" rows="4" maxlength="16000" />
      </label>
      <videoSettings v-if="!music && available" hideSingleMode resolutionOrder="catalog"
        :modes="[...available.names.values()]" :entries="options" :ratios="ratios" :audio="choice?.audio"
        :mode="JSON.stringify(available.mode)" :duration="duration" :resolution="resolution"
        :ratio="ratio" @update:ratio="params.ratio = $event" v-model:generateAudio="params.generateAudio"
        @update:mode="params.videoMode = $event" @update:duration="setDuration"
        @update:resolution="params.resolution = $event" />
    </fieldset>
    <span v-if="inputError" class="failure" role="alert">{{ inputError }}</span>
    <progress v-if="running" aria-label="生成中" />
    <span class="failure" v-if="card.task?.message" role="alert">{{ card.task.message }}</span>
    <button v-if="card.task?.state === 'unknown'" class="primary" @click="emit('recover')">
      <icon-refresh />查询原任务
    </button>
    <button v-if="card.task?.missing && card.pending?.requestId === card.task.requestId" class="primary" @click="emit('retry')">
      <icon-refresh />按原编号重传原素材和参数
    </button>
    <button v-else-if="card.task?.state !== 'unknown'" class="primary" :disabled="running || !!inputError || (!!account && !choice)" @click="submit">
      <icon-player-play :size="16" />
      {{ running ? "生成中" : (account ? "生成" : "登录后生成") + (music ? "音乐" : "视频") }}
    </button>
    <select v-if="card.outputs.length > 1" aria-label="当前输出" :value="outputIndex"
      @change="card.outputIndex = Number(($event.target as HTMLSelectElement).value); emit('edit')">
      <option v-for="(_, i) in card.outputs" :key="i" :value="i">输出 {{ i + 1 }}</option>
    </select>
    <assetView v-if="card.outputs[outputIndex]" :blob="card.outputs[outputIndex]" :name="(params.title || card.kind) + '-' + (outputIndex + 1)" />
  </div>
</template>

<script setup lang="ts">
import { computed, watch } from "vue";
import musicEditor from "@coda/canvas/musicEditor";
import { songFields } from "@coda/canvas/music";
import { IconPlayerPlay, IconRefresh } from "@tabler/icons-vue";
import { groupModels, resolveModelChoice, offlineModelHint } from "@coda/contracts/modelCatalog";
import videoSettings from "@coda/canvas/videoSettings";
import { defaultDuration, referenceCounts, videoDurations, videoRatios, videoResolutions } from "@coda/canvas/video";
import { sourceBlob, type Card } from "./board";
import { referenceKind, musicReferenceError, videoOptions } from "./references";
import type { Account, Model, Parameters } from "./types";
import assetView from "./assetView.vue";

const props = defineProps<{
  card: Card; account: Account | null; models: Model[]; loading: boolean; sources: Card[];
}>();
const emit = defineEmits<{
  edit: []; login: []; recover: []; retry: []; generate: [params: Parameters];
}>();
const params = computed(() => props.card.params);
const running = computed(() => props.card.task?.state === "running");
const music = computed(() => props.card.kind === "music");
const choices = computed(() => props.models.filter(item => item.kind === props.card.kind));
const groups = computed(() => groupModels(choices.value));
const choice = computed(() => params.value.modelId
  ? resolveModelChoice(params.value.modelId, choices.value)
  : choices.value[0]);
const modelHint = computed(() => {
  if (props.loading) return "加载模型中";
  if (params.value.modelId) return offlineModelHint;
  return choices.value.length ? "选择模型" : "当前账号暂无可用模型";
});
const caps = computed(() => choice.value?.music);
const canToggle = computed(() => !caps.value?.customOnly && caps.value?.simpleMode !== false);
const custom = computed(() => music.value && (!canToggle.value || params.value.custom));
const fields = computed(() => songFields(caps.value, !!custom.value, params.value.instrumental));
watch(params, () => emit("edit"), { deep: true, flush: "sync" });
const outputIndex = computed(() => props.card.outputIndex ?? props.card.outputs.length - 1);
const labels = { image: "参考图", audio: "参考音频", video: "参考视频" };
const references = computed(() => props.sources.flatMap(card => {
  const file = sourceBlob(card);
  const kind = file && referenceKind(file.type);
  return kind ? [kind] : [];
}));
const sourceNames = computed(() => props.sources.map(source => {
  const file = sourceBlob(source);
  const kind = file && referenceKind(file.type);
  const index = source.outputIndex ?? source.outputs.length - 1;
  const suffix = source.outputs.length > 1 ? "（输出 " + (index + 1) + "）" : "";
  return (kind ? labels[kind] : "文本") + " " + source.serial + suffix;
}));
const available = computed(() => choice.value && !music.value
  ? videoOptions(choice.value, references.value, params.value.videoMode) : undefined);
const options = computed(() => available.value?.entries ?? []);
const inputError = computed(() => {
  if (!choice.value) return;
  if (music.value) return musicReferenceError(choice.value, !!custom.value, references.value);
  if (!options.value.length) return references.value.length ? "当前模型不支持此参考素材组合" : "当前模型需要参考素材";
});

const ratios = computed(() => videoRatios(choice.value?.ratios ?? [], choice.value?.adaptiveRequiresInput,
  referenceCounts(references.value)));
const ratio = computed(() => ratios.value.find(value => value === params.value.ratio));
const duration = computed(() => defaultDuration(videoDurations(options.value), params.value.duration));
const resolutions = computed(() => videoResolutions(options.value, duration.value, "catalog"));
const resolution = computed(() => resolutions.value.find(item => item === params.value.resolution) ?? resolutions.value[0]);

function selectModel(modelId: string) {
  Object.assign(params.value, { modelId, duration: undefined, resolution: undefined, ratio: undefined,
    variantId: undefined, generateAudio: undefined, videoMode: undefined });
}

function setDuration(value?: number) {
  params.value.duration = value;
  params.value.resolution = resolution.value;
}

function submit() {
  if (!props.account) return emit("login");
  if (!choice.value || running.value || inputError.value) return;
  const input = { ...params.value, modelId: choice.value.modelId };
  const text = props.sources.filter(item => item.kind === "text").map(item => item.params.prompt);
  if (custom.value) {
    input.style = [...text, input.style].filter(Boolean).join("\n");
  } else input.prompt = [...text, input.prompt].filter(Boolean).join("\n");
  if (music.value) {
    if (!fields.value.some(field => field.key === "duration")) delete input.duration;
  } else {
    input.videoMode = JSON.stringify(available.value?.mode);
    input.duration = duration.value;
    input.resolution = resolution.value;
    input.ratio = ratio.value;
    if (choice.value.audio !== "optional") input.generateAudio = choice.value.audio || undefined;
  }
  emit("generate", input);
}
</script>
