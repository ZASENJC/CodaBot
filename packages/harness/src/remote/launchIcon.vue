<template>
  <component :is="modelIcon" v-if="launch === 'grok' && modelIcon" class="launchIcon" model="grok" :size="size" aria-hidden="true" />
  <img v-else-if="logo" class="launchIcon" :class="{ monochrome: launch === 'codex' }" :src="logo" :width="size" :height="size" alt="" aria-hidden="true" />
  <icon-terminal-2 v-else class="launchIcon" :size="size" aria-hidden="true" />
</template>

<script setup lang="ts">
import { computed } from "vue";
import { tryUseHost } from "../host";
import { IconTerminal2 } from "@tabler/icons-vue";
import type { AcpVendor } from "@coda/contracts/harnessAcp";
import type { HarnessRemoteLaunch } from "@coda/contracts/harnessRemote";
import antigravityLogo from "../acp/antigravityLogo.svg";
import codexLogo from "../acp/codexLogo.svg";
import deepseekLogo from "../acp/deepseekLogo.svg";
import claudeCodeLogo from "../cc/claudeCodeLogo.svg";

// 终端里跑的程序或会话所用内核的标志：CLI Agent 用官方标志，其余用终端图标。
const props = withDefaults(defineProps<{ launch: string; size?: number }>(), { size: 16 });
const modelIcon = tryUseHost()?.components.modelIcon;
const logos: Partial<Record<HarnessRemoteLaunch | AcpVendor, string>> = { claude: claudeCodeLogo, claudeCode: claudeCodeLogo, codex: codexLogo, agy: antigravityLogo, dsh: deepseekLogo };
const logo = computed(() => logos[props.launch as HarnessRemoteLaunch | AcpVendor]);
</script>

<style scoped lang="scss">
.launchIcon {
  flex-shrink: 0;

  &.monochrome {
    .dark & { filter: invert(1); }
  }
}
</style>
