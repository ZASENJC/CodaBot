<template>
  <template v-if="sizes.length">
    <div class="sectionLabel">分辨率</div>
    <div class="sizeOptions" role="radiogroup" aria-label="图片分辨率">
      <label v-for="item in sizes" :key="item" class="sizeOption">
        <input v-model="size" type="radio" :name="name" :value="item" :disabled="disabled"><span>{{ item }}</span>
      </label>
    </div>
  </template>
  <template v-if="ratios.length">
    <div class="sectionLabel">比例</div>
    <div class="ratioOptions" role="group" aria-label="图片比例">
      <button v-for="item in ratios" :key="item" type="button" class="ratioButton" :disabled="disabled"
        :aria-label="`比例 ${item}`" :aria-pressed="ratio === item" @click="ratio = item">
        <span class="ratioShape" :style="ratioShape(item)" aria-hidden="true" />
        <span>{{ item }}</span>
      </button>
    </div>
  </template>
</template>

<script setup lang="ts">
import { useId } from "vue";
import { ratioShape } from "./image";

defineProps<{ sizes: string[]; ratios: string[]; disabled?: boolean }>();
const size = defineModel<string>("size", { required: true });
const ratio = defineModel<string>("ratio", { required: true });
const name = useId();
</script>

<style scoped lang="scss">
.sectionLabel {
  margin-bottom: var(--uiSpace8);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontLabel);
  font-weight: 500;
}

.sizeOptions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--uiSpace6);
  margin-bottom: var(--uiSpace16);

  .sizeOption {
    position: relative;
    flex: 1;
    input { position: absolute; inset: 0; margin: 0; opacity: 0; cursor: pointer; &:disabled { cursor: not-allowed; } }
    span {
      display: block;
      padding: 8px 12px;
      border-radius: var(--uiRadiusFull);
      outline: 1px solid var(--uiBorderDefault);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);
      font-size: var(--uiFontBody);
      font-weight: 500;
      line-height: 1;
      text-align: center;
      white-space: nowrap;
      transition: background-color var(--uiDurationFast) var(--uiEaseStandard), color var(--uiDurationFast) var(--uiEaseStandard);
    }
    &:hover span { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
    input:checked + span { background: var(--uiBrandTint); color: var(--uiBrandText); }
    input:focus-visible + span { background: var(--uiFocusPlate); }
    input:disabled + span { opacity: 0.5; }
  }
}

.ratioOptions {
  display: grid;
  grid-template-columns: repeat(5, minmax(0, 1fr));
  gap: var(--uiSpace8);

  .ratioButton {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace8);
    height: 60px;
    margin: 0;
    padding: 8px 4px;
    border: 0;
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font: 500 var(--uiFontLabel)/1 var(--uiFontSans);
    font-variant-numeric: tabular-nums;
    cursor: pointer;

    &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
    &[aria-pressed="true"] { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
    &:disabled { opacity: 0.5; cursor: not-allowed; }
  }

  .ratioShape {
    display: inline-block;
    flex-shrink: 0;
    box-sizing: border-box;
    border: 1px solid currentColor;
    border-radius: 2px;
  }
}
</style>
