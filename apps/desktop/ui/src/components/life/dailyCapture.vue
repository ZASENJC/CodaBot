<template>
  <actionButton :disabled="busy || scanning" :aria-pressed="listening" @click="toggleVoice">
    {{ listening ? "结束录音" : "语音" }}
  </actionButton>
  <actionButton :disabled="busy || listening" :loading="scanning" @click="pagesInput?.click()">扫描</actionButton>
  <input ref="pagesInput" type="file" accept="image/png,image/jpeg,image/webp" multiple hidden @change="scan" />
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref } from "vue";
import { createBrowserAsr, isBrowserAsrSupported } from "@coda/asr";
import actionButton from "@coda/ui/actionButton";
import type { LifeEntry, LifeUpload } from "@coda/contracts/clientPolicy";
import { toast } from "@/components/ui/toast";
import { lifeRequest } from "./records";
import { readBase64 } from "./collect";

const props = defineProps<{ busy: boolean; previous: string }>();
const emit = defineEmits<{
  voice: [text: string];
  recording: [active: boolean];
  scan: [items: LifeEntry[], upload: LifeUpload];
}>();
const pagesInput = ref<HTMLInputElement>();
const scanning = ref(false);
const listening = ref(false);
let speech: ReturnType<typeof createBrowserAsr> | undefined;
let disposed = false;

function toggleVoice() {
  if (listening.value) { speech?.stop(); return; }
  if (!isBrowserAsrSupported()) { toast.info("系统未提供语音识别，可选择音频原件收纳"); return; }
  try {
    speech?.destroy();
    const prefix = props.previous ? props.previous + "\n" : "";
    speech = createBrowserAsr({
      lang: "zh-CN",
      onStateChange: state => {
        listening.value = state !== "idle" && state !== "destroyed";
        emit("recording", listening.value);
      },
      onResult: result => { if (result.text) emit("voice", prefix + result.text); },
      onError: error => toast.error(error.message),
    });
    speech.start();
  } catch (error) { toast.error(error instanceof Error ? error.message : "无法开始录音"); }
}

async function scan() {
  const files = Array.from(pagesInput.value?.files ?? []);
  if (pagesInput.value) pagesInput.value.value = "";
  if (!files.length) return;
  if (files.length > 20 || files.reduce((size, file) => size + file.size, 0) > 32 * 1024 * 1024) {
    toast.warning("扫描最多 20 页，合计 32 MB");
    return;
  }
  scanning.value = true;
  try {
    const pages = [];
    for (const file of files) pages.push({ name: file.name, content: await readBase64(file) });
    const response = await lifeRequest({ action: "scan", pages });
    if (response.file && !disposed) emit("scan", response.items, { name: "扫描件.pdf", content: response.file });
  } catch (error) { toast.error(error instanceof Error ? error.message : "扫描失败"); }
  finally { scanning.value = false; }
}
onBeforeUnmount(() => { disposed = true; speech?.destroy(); });
</script>
