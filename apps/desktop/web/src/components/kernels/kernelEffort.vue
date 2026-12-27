<template>
  <thinkingSlider
    v-if="choices.length"
    :modelValue="option.currentValue"
    :customOptions="choices"
    :allowDefault="allowDefault"
    :disabled="disabled"
    @commit="emit('commit', $event)" />
</template>

<script setup lang="ts">
import { computed } from "vue";
import type { AcpConfigOption } from "@coda/contracts/harnessAcp";
import thinkingSlider from "@/components/thinkingSlider.vue";
import { buildNativeThinkingOptions } from "@/lib/thinkingLevel";

// 本机内核的思考强度：档位由内核给出，外观与其他模型的滑块一致。
const props = defineProps<{ option: AcpConfigOption; disabled?: boolean }>();
const emit = defineEmits<{ commit: [value: string] }>();

// 空值项（`dsh` 的「跟随模型默认」）放在滑块的「默认」位置。
const allowDefault = computed(() => props.option.options.some(choice => !choice.value.trim()));
const choices = computed(() => buildNativeThinkingOptions(
  props.option.options.map(choice => ({ key: choice.value, name: choice.name })),
  allowDefault.value,
));
</script>
