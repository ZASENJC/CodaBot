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
      <template v-if="music">
        <div class="optionRow" v-if="canToggle || allowInstrumental">
          <label v-if="canToggle"><input type="checkbox" v-model="params.custom" @change="emit('edit')">自定义</label>
          <label v-if="allowInstrumental"><input type="checkbox" v-model="params.instrumental" @change="emit('edit')">纯音乐</label>
        </div>
        <select v-if="caps?.variants" v-model="params.variantId" aria-label="版本" @change="emit('edit')">
          <option :value="undefined">默认版本</option>
          <option v-for="variant in caps.variants" :key="variant.id" :value="variant.id">{{ variant.label }}</option>
        </select>
        <template v-if="custom">
          <label v-if="supports('title')">歌名<input v-model="params.title" maxlength="256" @input="emit('edit')"></label>
          <label v-if="supports('style')">音乐风格<textarea v-model="params.style" rows="2" maxlength="4000" @input="emit('edit')" /></label>
          <label v-if="supports('lyrics') && !params.instrumental && !caps?.instrumentalOnly">
            歌词<textarea v-model="params.lyrics" rows="4" maxlength="16000" @input="emit('edit')" />
          </label>
          <label v-if="caps && !caps.customOnly && supports('negativeTags')">
            排除风格<input v-model="params.negativeTags" maxlength="1000" @input="emit('edit')">
          </label>
          <select v-if="caps && !caps.customOnly && supports('vocalGender') && !params.instrumental && !caps.instrumentalOnly"
            aria-label="人声" v-model="params.vocalGender" @change="emit('edit')">
            <option :value="undefined">默认人声</option>
            <option value="m">男声</option>
            <option value="f">女声</option>
          </select>
        </template>
        <label v-if="canSetDuration">时长（秒）
          <input type="number" :min="caps?.modelFamily === 'suno' ? 10 : 1" :max="caps?.durationMax ?? 360"
            :value="params.duration" @input="setMusicDuration">
        </label>
      </template>
      <label v-if="!custom">
        {{ music ? "创作灵感" : "画面描述" }}
        <textarea v-model="params.prompt" rows="4" maxlength="16000" @input="emit('edit')" />
      </label>
      <template v-if="!music">
        <select v-if="available && available.names.size > 1" aria-label="视频模式" :value="JSON.stringify(available.mode)"
          @change="params.videoMode = ($event.target as HTMLSelectElement).value; emit('edit')">
          <option v-for="[key, mode] in available.names" :key="key" :value="key">{{ modeTitle(mode) }}</option>
        </select>
        <div class="optionRow" v-if="durations.length || resolutions.length || ratios.length">
          <select v-if="durations.length" aria-label="时长" :value="duration" @change="setDuration">
            <option v-for="n in durations" :value="n" :key="n">{{ n }} 秒</option>
          </select>
          <select v-if="resolutions.length" aria-label="分辨率" :value="resolution" @change="params.resolution = ($event.target as HTMLSelectElement).value; emit('edit')">
            <option v-for="size in resolutions" :value="size" :key="size">{{ size }}</option>
          </select>
          <select v-if="ratios.length" aria-label="画幅" :value="ratio ?? ''"
            @change="params.ratio = ($event.target as HTMLSelectElement).value || undefined; emit('edit')">
            <option value="">默认比例</option>
            <option v-for="item in ratios" :value="item" :key="item">{{ item === "adaptive" ? "自适应" : item }}</option>
          </select>
        </div>
        <label v-if="choice?.audio === 'optional'"><input type="checkbox" v-model="params.generateAudio" @change="emit('edit')">生成声音</label>
      </template>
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
import { computed } from "vue";
import { IconPlayerPlay, IconRefresh } from "@tabler/icons-vue";
import { groupModels, resolveModelChoice, offlineModelHint } from "@coda/contracts/modelCatalog";
import type { VideoMode } from "@coda/providers/types";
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
const supports = (name: string) => !caps.value || caps.value.supportedParams.includes(name);
const allowInstrumental = computed(() => supports("instrumental") && !caps.value?.instrumentalOnly);
const canSetDuration = computed(() => music.value && caps.value && supports("duration") &&
  (custom.value || !caps.value.sources.max));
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

function modeTitle(mode: VideoMode) {
  if (Array.isArray(mode)) return "多模态参考";
  const titles = { singleImage: "单图生成", startEndRequired: "首尾帧", endFrameOptional: "首帧与可选尾帧",
    startFrameOptional: "可选首帧与尾帧", text: "文生视频" };
  return titles[mode];
}

function setMusicDuration(event: Event) {
  const seconds = (event.target as HTMLInputElement).valueAsNumber;
  params.value.duration = Number.isFinite(seconds) ? seconds : undefined;
  emit("edit");
}

const ratios = computed(() => {
  const items = choice.value?.ratios ?? [];
  return choice.value?.adaptiveRequiresInput && !references.value.length
    ? items.filter(value => value !== "adaptive") : items;
});
const ratio = computed(() => ratios.value.find(value => value === params.value.ratio));
const durations = computed(() => [...new Set(options.value.flatMap(item => item.duration))].sort((a, b) => a - b));
const duration = computed(() => durations.value.find(n => n === params.value.duration)
  ?? (durations.value.includes(5) ? 5 : durations.value[0]));
const resolutions = computed(() => [...new Set(options.value
  .filter(item => item.duration.includes(duration.value)).flatMap(item => item.resolution))]);
const resolution = computed(() => resolutions.value.find(item => item === params.value.resolution) ?? resolutions.value[0]);

function selectModel(modelId: string) {
  Object.assign(params.value, { modelId, duration: undefined, resolution: undefined, ratio: undefined,
    variantId: undefined, generateAudio: undefined, videoMode: undefined });
  emit("edit");
}

function setDuration(event: Event) {
  params.value.duration = Number((event.target as HTMLSelectElement).value);
  params.value.resolution = resolution.value;
  emit("edit");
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
    if (!canSetDuration.value) delete input.duration;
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
