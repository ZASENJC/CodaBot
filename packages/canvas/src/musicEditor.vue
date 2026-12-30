<template>
  <div class="musicEditor">
    <div class="modelControlRow">
      <slot name="model" />
      <div v-if="music?.variants?.length" class="field compactField">
        <span class="fieldLabel">模型版本</span>
        <div class="segmentedControl" role="group" aria-label="模型版本">
          <button v-if="compact" type="button" :aria-pressed="!draft.variantId" :disabled="disabled" @click="draft.variantId = undefined">默认</button>
          <button
            v-for="variant in music.variants"
            :key="variant.id"
            type="button"
            :aria-pressed="draft.variantId === variant.id"
            :disabled="disabled"
            @click="draft.variantId = variant.id">
            {{ variant.label }}
          </button>
        </div>
      </div>
      <div v-if="compact && ((!music?.customOnly && music?.simpleMode !== false) || (show('instrumental') && !music?.instrumentalOnly))" class="optionRow">
        <label v-if="!music?.customOnly && music?.simpleMode !== false">
          <input type="checkbox" :checked="mode === 'custom'" @change="mode = ($event.target as HTMLInputElement).checked ? 'custom' : 'simple'">自定义
        </label>
        <label v-if="show('instrumental') && !music?.instrumentalOnly"><input v-model="draft.instrumental" type="checkbox">纯音乐</label>
      </div>
      <div v-else-if="!compact && !template && operation === 'generate'" class="field compactField">
        <span class="fieldLabel">创作模式</span>
        <div class="modeInline">
          <div class="segmentedControl" role="group" aria-label="创作模式">
            <button
              type="button"
              :class="{ selected: mode === 'simple' }"
              :aria-pressed="mode === 'simple'"
              :disabled="disabled || music?.customOnly || music?.simpleMode === false"
              @click="mode = 'simple'">
              {{ (music?.sources.max ?? 0) > 0 ? "灵感 / 参考" : "灵感模式" }}
            </button>
            <button
              type="button"
              :class="{ selected: mode === 'custom' }"
              :aria-pressed="mode === 'custom'"
              :disabled="disabled"
              @click="mode = 'custom'">
              自定义模式
            </button>
          </div>
          <label v-if="show('instrumental')" class="toggleChip" :class="{ checked: draft.instrumental, disabled: disabled || music?.instrumentalOnly }">
            <input v-model="draft.instrumental" type="checkbox" :disabled="disabled || music?.instrumentalOnly" />
            <span>纯音乐</span>
          </label>
        </div>
      </div>
      <div v-if="!template && operation === 'speech' && music?.simpleMode === true" class="field compactField">
        <span class="fieldLabel">语音模式</span>
        <div class="segmentedControl" role="group" aria-label="语音模式">
          <button
            type="button"
            :class="{ selected: mode !== 'simple' }"
            :aria-pressed="mode !== 'simple'"
            :disabled="disabled"
            @click="mode = 'custom'">
            文稿模式
          </button>
          <button
            type="button"
            :class="{ selected: mode === 'simple' }"
            :aria-pressed="mode === 'simple'"
            :disabled="disabled"
            @click="mode = 'simple'">
            灵感模式
          </button>
        </div>
      </div>
      <div v-if="show('vocalGender')" class="field compactField">
        <span class="fieldLabel">人声</span>
        <div class="segmentedControl" role="group" aria-label="人声">
          <button type="button" :aria-pressed="draft.vocalGender === undefined" :disabled="disabled" @click="draft.vocalGender = undefined">自动</button>
          <button type="button" :aria-pressed="draft.vocalGender === 'f'" :disabled="disabled" @click="draft.vocalGender = 'f'">女声</button>
          <button type="button" :aria-pressed="draft.vocalGender === 'm'" :disabled="disabled" @click="draft.vocalGender = 'm'">男声</button>
        </div>
      </div>
    </div>

    <div v-if="operation !== 'generate' && toggleFields.length" class="checkRow">
      <label v-for="field in toggleFields" :key="field.key" class="toggleChip" :class="{ checked: values[field.key], disabled }">
        <input v-model="values[field.key]" type="checkbox" :disabled="disabled" />
        <span>{{ field.label }}</span>
      </label>
    </div>

    <slot />
    <div v-if="workFields.length" class="workGrid">
      <label
        v-for="field in workFields"
        :key="field.key"
        class="field"
        :class="{ fullSpan: field.kind === 'text' && field.key !== 'title' && field.key !== 'negativeTags' }">
        <span class="fieldLabel">{{ fieldLabel(field.key, field.label) }}<template v-if="field.key === 'negativeTags' && operation === 'add_vocals'">（{{ Array.from(draft.negativeTags ?? "").length }} 字符）</template></span>
        <textarea v-if="field.kind === 'text' && field.key !== 'title' && field.key !== 'negativeTags'" v-model="values[field.key]" :disabled="disabled" rows="2" :maxlength="compact ? 4000 : undefined" :placeholder="compact ? undefined : fieldPlaceholder(field.key)" />
        <input v-else-if="field.kind === 'text'" :maxlength="compact ? (field.key === 'title' ? 256 : 1000) : undefined" v-model="values[field.key]" :disabled="disabled" :placeholder="compact ? undefined : `输入${fieldLabel(field.key, field.label)}…`" />
        <select v-else-if="field.kind === 'key'" v-model="values[field.key]" :disabled="disabled">
          <option value="">默认</option>
          <option v-for="key in music?.soundKeys" :key="key" :value="key">{{ key }}</option>
        </select>
        <select v-else-if="field.kind === 'stem'" v-model="values[field.key]" :disabled="disabled">
          <option value="">请选择</option>
          <option v-for="name in stemNames" :key="name" :value="name">{{ stemLabels[name] }}</option>
        </select>
        <input v-else v-model.number="values[field.key]" type="number" :min="field.min" :max="field.max" :step="field.step ?? 1" :disabled="disabled" />
      </label>
    </div>

    <label v-if="show('prompt') && operation === 'generate'" class="field">
      <span class="fieldLabel">创作灵感</span>
      <textarea v-model="draft.prompt" :maxlength="compact ? 16000 : undefined" :disabled="disabled" rows="4" :placeholder="compact ? undefined : '描述歌曲主题、曲风氛围、配器或情绪走向…'" />
    </label>

    <div v-if="show('lyrics')" class="field">
      <div class="fieldHeader">
        <label :for="lyricsId" class="fieldLabel">歌词</label>
        <div v-if="!compact" class="lyricTags" aria-label="插入段落标记">
          <button v-for="tag in lyricTags" :key="tag" type="button" :disabled="disabled" @click="appendTag(tag)">+ {{ tag }}</button>
        </div>
      </div>
      <textarea :id="lyricsId" :maxlength="compact ? 16000 : undefined" v-model="draft.lyrics" :disabled="disabled" rows="6" :placeholder="compact ? undefined : '输入歌词内容，点击右上角标签可快速插入段落结构…'" />
    </div>

    <label v-if="show('fullLyrics')" class="field">
      <span class="fieldLabel">替换后的完整歌词</span>
      <textarea v-model="draft.fullLyrics" :disabled="disabled" rows="5" placeholder="输入替换片段后的完整歌词…" />
    </label>

    <label v-if="compact && show('duration')" class="field">
      时长（秒）
      <input type="number" :min="music?.modelFamily === 'suno' ? 10 : 1" :max="music?.durationMax ?? 360"
        :value="draft.duration" @input="changeDuration">
    </label>
    <details v-else-if="advancedFields.length" class="advanced">
      <summary>高级参数</summary>
      <div class="advancedGrid">
        <label v-for="field in advancedFields" :key="field.key" class="field">
          <span class="fieldLabel">{{ field.label }}</span>
          <input
            v-model.number="values[field.key]"
            type="number"
            :min="field.key === 'duration' && music?.modelFamily === 'suno' ? 10 : field.min"
            :max="field.key === 'duration' ? music?.durationMax ?? 360 : field.max"
            :step="field.step ?? 1"
            :disabled="disabled" />
        </label>
      </div>
    </details>
  </div>
</template>

<script setup lang="ts">
import { computed, useId } from "vue";
import { stemNames, stemLabels } from "@coda/music/operations";
import type { MusicDraft, MusicModelCapabilities, MusicOperation } from "@coda/music/types";
import type { musicFields } from "./music";

const props = defineProps<{
  draft: Partial<MusicDraft>;
  fields: typeof musicFields;
  music?: MusicModelCapabilities;
  operation: MusicOperation;
  compact?: boolean;
  template?: boolean;
  disabled?: boolean;
}>();
const mode = defineModel<MusicDraft["mode"]>("mode");
const draft = computed(() => props.draft);
const values = computed(() => props.draft as unknown as Record<string, any>);
const lyricTags = ["Verse", "Chorus", "Bridge", "Outro"];
const lyricsId = useId();
const advancedKeys = ["styleWeight", "weirdnessConstraint", "audioWeight", "duration", "variety"];
const workFields = computed(() => props.fields.filter(field => field.kind !== "boolean" && !advancedKeys.includes(field.key) && !["lyrics", "fullLyrics", "vocalGender"].includes(field.key) && !(field.key === "prompt" && props.operation === "generate")));
const advancedFields = computed(() => props.fields.filter(field => advancedKeys.includes(field.key) && !(props.template && ["styleWeight", "audioWeight", "variety"].includes(field.key))));
const toggleFields = computed(() => props.fields.filter(field => field.kind === "boolean"));
function show(key: string) { return props.fields.some(field => field.key === key); }
function fieldLabel(key: string, label: string) {
  if (key === "title") return "作品名称";
  if (key === "style") return props.operation === "speech" ? "语气 / 音色描述" : "音乐风格";
  if (key === "prompt") return props.operation === "speech" ? (mode.value === "simple" ? "场景描述" : "朗读文稿") : props.operation === "replace_section" ? "替换片段歌词" : "描述";
  return label;
}
function fieldPlaceholder(key: string) {
  if (key === "prompt") {
    if (props.operation === "speech") return mode.value === "simple" ? "描述语音场景，模型将自动撰写朗读文稿…" : "输入待朗读或演唱的文本内容…";
    if (props.operation === "replace_section") return "输入要替换该片段的新歌词…";
    if (props.operation === "lyrics") return props.music?.promptMax ? `输入歌词主题或故事梗概（最多 ${props.music.promptMax} 字）…` : "输入歌词主题或故事梗概…";
    if (props.operation === "sounds") return "描述想要的音效或采样特征（最多 500 字）…";
  }
  if (key === "style" && props.operation === "speech") return "输入语气、音色、情绪或场景风格…";
  return "输入风格、乐器或情绪描述…";
}
function changeDuration(event: Event) {
  const seconds = (event.target as HTMLInputElement).valueAsNumber;
  draft.value.duration = Number.isFinite(seconds) ? seconds : undefined;
}
function appendTag(tag: string) { draft.value.lyrics = `${draft.value.lyrics?.trimEnd() ?? ""}${draft.value.lyrics?.trim() ? "\n" : ""}[${tag}]\n`; }
</script>

<style scoped>
.musicEditor {
  display: contents;
}
</style>
