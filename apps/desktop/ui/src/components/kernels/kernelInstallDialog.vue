<template>
  <modalDialog :modelValue="Boolean(item)" :title="title" width="460px" @update:modelValue="value => { if (!value) emit('close'); }">
    <div class="installBody">
      <segmentedRadio v-if="choices.length > 1" v-model="target" :options="choices" block />
      <dl class="installFacts">
        <div v-for="fact in facts" :key="fact[0]"><dt>{{ fact[0] }}</dt><dd>{{ fact[1] }}</dd></div>
      </dl>
      <p v-if="shown?.candidate">{{ compatibilityLabel(shown.candidate) }} {{ compatibilityDetails(shown.candidate) }}</p>
      <checkBox v-if="target === 'managed'" v-model="mirror">使用国内镜像下载</checkBox>
    </div>
    <template #footer>
      <actionButton variant="secondary" size="medium" compactTouch @click="emit('close')">取消</actionButton>
      <actionButton variant="ink" size="medium" compactTouch @click="confirm">{{ shown?.path && target !== "managed" ? "更新" : "安装" }}</actionButton>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { computed, ref, shallowRef, watch } from "vue";
import type { KernelInfo, KernelInstallTarget } from "@coda/contracts/harnessKernels";
import actionButton from "@coda/ui/actionButton";
import checkBox from "@coda/ui/checkBox";
import modalDialog from "@coda/ui/modalDialog";
import segmentedRadio from "@coda/ui/segmentedRadio";
import { compatibilityDetails, compatibilityLabel, sourceLabel, type KernelInstallRequest } from "@/lib/localKernels";

// 安装或更新一个本机内核前的确认：版本、来源与装到哪里。设置页与内核选择页共用。
const props = defineProps<{ item?: KernelInfo }>();
const emit = defineEmits<{ close: []; install: [request: KernelInstallRequest] }>();

// 关闭动画期间仍显示刚才的内容。
const shown = shallowRef<KernelInfo>();
const target = ref<KernelInstallTarget>("official");
const mirror = ref(false);

const choices = computed(() => {
  const item = shown.value;
  if (!item) return [];
  if (item.kernel !== "dsh") return [{ value: item.path ? "update" : "official", label: "" }] as { value: KernelInstallTarget; label: string }[];
  const list: { value: KernelInstallTarget; label: string }[] = [{ value: "managed", label: "Coda 新装一份" }];
  const existing = item.dsh?.existing;
  if (existing?.source.kind === "npm" && existing.version !== item.latest) list.push({ value: "existing", label: "更新原有的" });
  return list;
});
const title = computed(() => shown.value?.kernel === "dsh" && shown.value.path && !shown.value.available
  ? "选择兼容的 DeepSeek Harness 版本" : (shown.value?.path ? `更新 ${shown.value.label}` : `安装 ${shown.value?.label ?? ""}`));

const facts = computed<[string, string][]>(() => {
  const item = shown.value;
  if (!item) return [];
  const version = item.latest ?? "最新版";
  switch (target.value) {
    case "managed":
      return [
        ["版本", version],
        ["来源", "npm 上的官方包，以及 Node.js 官方程序"],
        ["位置", "Coda 的数据目录，不改动你原有的 dsh"],
        ["占用", "约 1.1 GB"],
      ];
    case "existing":
      return [["版本", `${item.dsh?.existing?.version ?? "未知"} → ${version}`], ["方式", "npm，替换原来的程序"], ["位置", item.dsh?.existing?.path ?? ""]];
    case "update":
      return [
        ["版本", `${item.version ?? "未知"} → ${version}`], ["方式", `按原来的方式（${sourceLabel(item.source)}）`],
        ["位置", item.path ?? ""],
        ["说明", item.source?.kind === "official" || item.source?.kind === "brew"
          ? "由原安装渠道决定实际版本，更新后会重新检测" : "更新后会重新检测版本"],
      ];
    default:
      return [
        ["版本", version],
        ["来源", item.kernel === "codex" ? "OpenAI 官方安装程序" : "Google 官方安装程序"],
        ["位置", "当前用户目录，不需要管理员权限"],
        ["注意", item.configuredPath ? "原来指定的路径已失效，会改回自动查找" : "官方安装程序会把命令加入 PATH"],
      ];
  }
});

watch(() => props.item, item => {
  if (!item) return;
  shown.value = item;
  target.value = choices.value[0]?.value ?? "official";
}, { immediate: true });

function confirm() {
  const item = shown.value;
  if (!item) return;
  const revision = target.value === "existing" ? item.dsh?.existing?.revision : item.release.revision;
  if (!revision) return;
  emit("close");
  emit("install", { kernel: item.kernel, target: target.value, revision, mirror: target.value === "managed" && mirror.value });
}
</script>

<style scoped lang="scss">
.installBody {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace16);
}

.installFacts {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  margin: 0;

  > div {
    display: flex;
    gap: var(--uiSpace12);
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
  }

  dt {
    flex: 0 0 48px;
    color: var(--uiTextSecondary);
  }

  dd {
    min-width: 0;
    margin: 0;
    color: var(--uiTextPrimary);
    overflow-wrap: anywhere;
  }
}
</style>
