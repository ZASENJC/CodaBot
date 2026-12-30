<template>
  <slot :groups="groups">
    <label class="modelPicker">
      <icon-sparkles :size="17" />
      <span>{{ modelValue ? namer(modelValue).text : hint }}</span>
      <icon-chevron-down :size="14" />
      <select :aria-label="ariaLabel" :value="modelValue ?? ''" :disabled="disabled || !models.length"
        @change="emit('change', ($event.target as HTMLSelectElement).value)">
        <option disabled value="">{{ hint }}</option>
        <optgroup v-for="group in groups" :key="group.id" :label="group.label">
          <option v-for="{ model, id, ratio } in group.rows" :key="model.modelId" :value="model.modelId">
            {{ [model.label, id, ratio?.current].filter(Boolean).join(' · ') }}
          </option>
        </optgroup>
      </select>
    </label>
  </slot>
</template>

<script setup lang="ts" generic="T extends CatalogEntry & { modelId: string; pricing?: { groupRatio?: number; originalGroupRatio?: number } }">
import { computed } from "vue";
import { IconChevronDown, IconSparkles } from "@tabler/icons-vue";
import { createModelNamer, groupModels, modelRatio, type CatalogEntry } from "@coda/contracts/modelCatalog";

const props = defineProps<{
  models: readonly T[];
  modelValue?: string;
  hint?: string;
  ariaLabel?: string;
  disabled?: boolean;
}>();
const emit = defineEmits<{ change: [value: string] }>();
const namer = computed(() => createModelNamer(props.models));
const groups = computed(() => groupModels(props.models).map(({ id, label, models }) => ({
  id,
  label,
  rows: models.map(model => ({ model, id: namer.value(model.modelId).id, ratio: modelRatio(model.pricing) })),
})));
</script>

<style scoped lang="scss">
.modelPicker {
  position: relative;
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  width: 190px;
  min-width: 0;
  max-width: 100%;
  min-height: 30px;
  font-size: var(--uiFontBodySm);
  color: var(--uiTextPrimary);
  border-radius: var(--uiRadiusControl);
  &:focus-within { background: var(--uiFocusPlate); }
  span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; flex: 1; }
  select { position: absolute; inset: 0; width: 100%; opacity: 0; cursor: pointer; }
}
</style>
