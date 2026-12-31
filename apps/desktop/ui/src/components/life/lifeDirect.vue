<template>
  <modalDialog :modelValue="true" class="workDialog" width="560px" title="设备直连" @close="emit('close')">
    <div class="lifeDirect" :aria-busy="busy">
      <inlineAlert v-if="failure" type="error" showIcon>{{ failure }}</inlineAlert>
      <p v-if="peers && !peers.length">还没有可以直连的手机。先在手机的对话标题菜单中绑定主工作机，再到「设置 → 设备互联」批准。</p>
      <div v-for="peer in peers" :key="peer.id" class="device" role="group" :aria-label="peer.name">
        <div class="text">
          <strong>{{ peer.name }}</strong>
          <span>{{ state(peer) }}</span>
          <span v-if="peer.enabled && !peer.verified">在手机的「生活 → 设备直连」点「核对这台电脑」，再到这台电脑的「设置 → 设备互联」核对两边的数字。逐位相同并且都确认后开始同步。</span>
          <span v-if="peer.conflicts">有 {{ peer.conflicts }} 项规则冲突，请在手机上选择保留哪一份。选择前这些规则暂停自动套用。手机已停止直连时，在这里也停止即可恢复。</span>
          <span v-if="peer.note">{{ peer.note }}</span>
        </div>
        <actionButton v-if="peer.enabled && peer.verified" size="medium" variant="secondary" :disabled="busy" @click="synchronize(peer)">立即同步</actionButton>
        <actionButton size="medium" variant="secondary" :disabled="busy" @click="toggle(peer)">
          {{ peer.enabled ? "停止直连" : "开启直连" }}
        </actionButton>
      </div>
      <p>数据只在自己的设备上，服务器没有备份。传送时在两台设备上加密，接力只能看到密文。两端都开启后，双向交换全部生活记录、原件、固定偏好、分类、账户和子钱包，包括换号前留在本机的内容。后续删除也会同步。</p>
      <p>有变化且手机连着这台电脑时自动同步。手机不在线时只在本机标记待同步。</p>
    </div>
    <template #footer>
      <div class="dialogActions">
        <actionButton size="medium" :disabled="busy" @click="refresh">刷新状态</actionButton>
      </div>
    </template>
  </modalDialog>
</template>

<script setup lang="ts">
import { onMounted, ref } from "vue";
import type { LifeCommand, LifePeer } from "@coda/contracts/clientPolicy";
import actionButton from "@coda/ui/actionButton";
import inlineAlert from "@coda/ui/inlineAlert";
import modalDialog from "@coda/ui/modalDialog";
import { confirmLife, createLifeWriter, lifeRequest, momentLabel } from "./records";

const emit = defineEmits<{ close: [] }>();
const peers = ref<LifePeer[]>();
const busy = ref(false);
const failure = ref("");
const write = createLifeWriter();

async function run(send: () => ReturnType<typeof lifeRequest>) {
  if (busy.value) return;
  busy.value = true;
  failure.value = "";
  try {
    peers.value = (await send()).peers ?? [];
  } catch (error) {
    failure.value = error instanceof Error ? error.message : "读取设备状态失败";
    // 同步失败时仍要看到最新的待同步标记。
    peers.value = await lifeRequest({ action: "peers" }).then(result => result.peers ?? [], () => peers.value);
  } finally {
    busy.value = false;
  }
}
function state(peer: LifePeer) {
  if (!peer.enabled) return "未开启";
  if (!peer.verified) return "等待核对";
  const last = peer.lastSync ? "上次同步 " + momentLabel(peer.lastSync) : "尚未同步";
  return peer.pending ? "待同步 · " + last : last;
}
function synchronize(peer: LifePeer) {
  void run(() => lifeRequest({ action: "directSync", peer: peer.id }));
}
function refresh() {
  void run(() => lifeRequest({ action: "peers" }));
}
async function toggle(peer: LifePeer) {
  const message = peer.enabled
    ? "两端保留已有数据。手机也停止后，尚未选择的规则冲突以各自本机的版本为准。"
    : "手机端也开启后开始交换，已有的历史内容会一起合并。";
  if (!await confirmLife(peer.name + " · " + message, peer.enabled ? "停止" : "开启")) return;
  const command: LifeCommand = { action: "peers", peer: peer.id, enabled: !peer.enabled };
  await run(() => write(command));
}
onMounted(refresh);
</script>

<style scoped lang="scss">
.lifeDirect {
  display: grid;
  gap: var(--uiSpace12);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
  overflow-wrap: anywhere;

  .device {
    display: flex;
    align-items: center;
    gap: var(--uiSpace12);
    padding: var(--uiSpace12);
    background: var(--uiFillSubtle);
    border-radius: var(--uiRadiusControl);

    .text {
      display: grid;
      gap: var(--uiSpace4);
      flex: 1;
      min-width: 0;
      span { color: var(--uiTextSecondary); }
    }
  }
  p { margin: 0; color: var(--uiTextSecondary); }
}
</style>
