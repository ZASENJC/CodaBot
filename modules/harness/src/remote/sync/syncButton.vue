<template>
  <button
    type="button"
    class="syncButton"
    :class="{ on: differs }"
    :disabled="status.state === 'offline' || status.state === 'initializing'"
    :aria-expanded="store.syncOpen(status)"
    :title="title"
    @click="store.toggleSync(status)">
    <icon-git-commit :size="14" aria-hidden="true" />
    <span class="syncLabel">{{ syncLabel(status) }}</span>
  </button>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconGitCommit } from "@tabler/icons-vue";
import type { HarnessSyncStatus } from "@coda/contracts/harnessRemote";
import { headText, syncDiffers, syncLabel, userStopped } from "./syncFormat";
import { useSyncStore } from "./syncStore";

// 「同步」入口，与「联调」并排：只管两边交换 Git 提交。按钮上写差多少，点开上方的提醒卡再操作。
const props = defineProps<{ status: HarnessSyncStatus }>();
const store = useSyncStore();

const differs = computed(() => syncDiffers(props.status));
const stopped = computed(() => userStopped(props.status));
const title = computed(() => {
  const { git, localHead, remoteHead } = props.status;
  const lines = ["同步：两边交换 Git 提交，点了才传；没提交的改动不会传"];
  if (stopped.value) lines.push("已停止检查两边的提交，点开可恢复");
  else if (git.problem) lines.push(git.problem);
  else if (localHead && remoteHead) lines.push(`本机 ${headText(localHead)}，远端 ${headText(remoteHead)}`);
  return lines.join("\n");
});
</script>

<style lang="scss" scoped>
@use "./syncStyle" as *;

.syncButton { @include barButton; }
.syncLabel { overflow: hidden; text-overflow: ellipsis; }
</style>
