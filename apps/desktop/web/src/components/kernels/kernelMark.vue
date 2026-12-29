<template>
  <modelIcon v-if="kernel === 'grok'" model="grok" :size="size" class="kernelMark" aria-hidden="true" />
  <icon-terminal2 v-else-if="!logos[kernel]" :size="size" class="kernelMark" aria-hidden="true" />
  <img v-else class="kernelMark" :class="{ invert: kernel === 'codex' && darkTheme }" :src="logos[kernel]" :width="size" :height="size" alt="" draggable="false" />
</template>

<script setup lang="ts">
import { modelIcon } from "@coda/model-icons";
import { IconTerminal2 } from "@tabler/icons-vue";
import type { HarnessKernelFamily } from "@coda/contracts/harnessKernels";
import antigravityLogo from "@/assets/kernelLogos/antigravityLogo.svg";
import claudeCodeLogo from "@/assets/kernelLogos/claudeCodeLogo.svg";
import codexLogo from "@/assets/kernelLogos/codexLogo.svg";
import deepseekLogo from "@/assets/kernelLogos/deepseekLogo.svg";
import { darkTheme } from "@/stores/settings";

withDefaults(defineProps<{ kernel: HarnessKernelFamily; size?: number }>(), { size: 16 });

const logos: Partial<Record<HarnessKernelFamily, string>> = {
  agy: antigravityLogo, claude: claudeCodeLogo, claudeCode: claudeCodeLogo, codex: codexLogo, dsh: deepseekLogo,
};
</script>

<style scoped lang="scss">
.kernelMark {
  display: block;
  flex: none;
  object-fit: contain;

  &.invert {
    filter: invert(1);
  }
}
</style>
