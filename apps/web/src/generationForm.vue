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
        </template>
      </template>
      <label v-if="!custom">
        {{ music ? "创作灵感" : "画面描述" }}
        <textarea v-model="params.prompt" rows="4" maxlength="16000" @input="emit('edit')" />
      </label>
      <template v-if="!music">
        <div class="optionRow" v-if="durations.length || resolutions.length || choice?.ratios?.length">
          <select v-if="durations.length" aria-label="时长" :value="duration" @change="setDuration">
            <option v-for="n in durations" :value="n" :key="n">{{ n }} 秒</option>
          </select>
          <select v-if="resolutions.length" aria-label="分辨率" :value="resolution" @change="params.resolution = ($event.target as HTMLSelectElement).value; emit('edit')">
            <option v-for="size in resolutions" :value="size" :key="size">{{ size }}</option>
          </select>
          <select v-if="choice?.ratios?.length" aria-label="画幅" v-model="params.ratio" @change="emit('edit')">
            <option :value="undefined">默认比例</option>
            <option v-for="ratio in choice.ratios" :value="ratio" :key="ratio">{{ ratio }}</option>
          </select>
        </div>
        <label v-if="choice?.audio === 'optional'"><input type="checkbox" v-model="params.generateAudio" @change="emit('edit')">生成声音</label>
      </template>
    </fieldset>
    <progress v-if="running" aria-label="生成中" />
    <span class="failure" v-if="card.task?.message" role="alert">{{ card.task.message }}</span>
    <button v-if="card.task?.state === 'unknown'" class="primary" @click="emit('recover')">
      <icon-refresh />查询原任务
    </button>
    <button v-else class="primary" :disabled="running || (!!account && !choice)" @click="submit">
      <icon-player-play :size="16" />
      {{ running ? "生成中" : (account ? "生成" : "登录后生成") + (music ? "音乐" : "视频") }}
    </button>
    <assetView v-for="(blob, i) in card.outputs" :key="i" :blob="blob" :name="(params.title || card.kind) + '-' + (i + 1)" />
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconPlayerPlay, IconRefresh } from "@tabler/icons-vue";
import { groupModels, resolveModelChoice, offlineModelHint } from "@coda/contracts/modelCatalog";
import type { Card } from "./board";
import type { Account, Model, Parameters } from "./types";
import assetView from "./assetView.vue";

const props = defineProps<{
  card: Card; account: Account | null; models: Model[]; loading: boolean; sources: Card[];
}>();
const emit = defineEmits<{
  edit: []; login: []; recover: []; generate: [params: Parameters];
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
const sourceNames = computed(() => props.sources.map(source =>
  `${source.kind === "text" ? "文本" : "参考图"} ${source.serial}`));
const options = computed(() => {
  const all = choice.value?.options ?? [];
  const images = props.sources.filter(item => item.kind === "image").length;
  const modes = !images ? ["text"] : images === 1 ? ["singleImage", "endFrameOptional", "startFrameOptional", "references"]
    : images === 2 ? ["startEndRequired", "endFrameOptional", "startFrameOptional", "references"] : ["references"];
  const mode = modes.find(key => all.some(option => option.mode === key));
  return all.filter(item => item.mode === mode);
});
const durations = computed(() => [...new Set(options.value.flatMap(item => item.duration))]);
const duration = computed(() => durations.value.find(n => n === params.value.duration) ?? durations.value[0]);
const resolutions = computed(() => [...new Set(options.value
  .filter(item => item.duration.includes(duration.value)).flatMap(item => item.resolution))]);
const resolution = computed(() => resolutions.value.find(item => item === params.value.resolution) ?? resolutions.value[0]);

function selectModel(modelId: string) {
  Object.assign(params.value, { modelId, duration: undefined, resolution: undefined, ratio: undefined,
    variantId: undefined, generateAudio: undefined });
  emit("edit");
}

function setDuration(event: Event) {
  params.value.duration = Number((event.target as HTMLSelectElement).value);
  params.value.resolution = resolution.value;
  emit("edit");
}

function submit() {
  if (!props.account) return emit("login");
  if (!choice.value || running.value) return;
  const input = { ...params.value, modelId: choice.value.modelId };
  const text = props.sources.filter(item => item.kind === "text").map(item => item.params.prompt);
  if (custom.value) {
    input.style = [...text, input.style].filter(Boolean).join("\n");
  } else input.prompt = [...text, input.prompt].filter(Boolean).join("\n");
  if (!music.value) Object.assign(input, { duration: duration.value, resolution: resolution.value });
  emit("generate", input);
}
</script>
