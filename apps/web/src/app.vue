<template>
  <main>
    <canvasBoard v-if="board" :key="key" ref="editor" :initial="board" :ownerKey="key"
      :account="account" :media="media" :models="models" :loading="loadingModels" :recovered="pendingBoards.has(key)"
      @saved="forgetSnapshot" @login="openLogin" @notice="warn" />
    <header class="identityBar">
      <div class="brand">
        <img src="/logoMark.svg" alt="" width="32" height="32">
        <strong>Coda</strong><span>画布</span>
      </div>
      <button class="accountButton" :disabled="busy" @click="openLogin">
        <icon-user-circle :size="19" />
        {{ account?.name || "登录" }}
      </button>
    </header>
    <dialog ref="loginDialog" aria-label="账号" @click.self="loginDialog?.close()">
      <div class="loginPanel">
        <div class="titleRow">
          <strong>{{ account ? "当前账号" : "登录 Coda" }}</strong>
          <button aria-label="关闭" @click="loginDialog?.close()"><icon-x /></button>
        </div>
        <template v-if="account">
          <span>{{ platform }} · {{ account.name }}</span>
          <button class="choice" @click="leave" :disabled="busy"><icon-logout />退出登录</button>
        </template>
        <template v-else>
          <label v-if="hasGuestNodes"><input type="checkbox" v-model="carry">登录后复制当前画布到账号</label>
          <div class="loginSites" aria-live="polite" :aria-busy="loadingSites">
            <span v-if="loadingSites" role="status">正在获取登录平台…</span>
            <button v-for="site in sites" :key="site.tenant" class="choice" @click="login(site)" :disabled="busy">
              <icon-user-circle v-if="site.tenant === 'coda'" /><icon-building-community v-else />
              {{ site.label }} 账号<icon-arrow-up-right />
            </button>
            <div v-for="name in unavailablePartners" :key="name" class="partnerState">
              <icon-building-community />{{ name }}<span>当前 SSO 未开放</span>
            </div>
          </div>
        </template>
        <button v-if="siteError" class="choice" @click="loadSites" :disabled="busy"><icon-refresh />重新获取登录平台</button>
        <span v-if="loginMessage" role="alert">{{ loginMessage }}</span>
      </div>
    </dialog>
    <div v-if="message" class="notice" role="alert">
      {{ message }}<button aria-label="关闭提示" @click="message = ''"><icon-x /></button>
    </div>
  </main>
</template>

<script setup lang="ts">
import { computed, onMounted, ref, shallowRef } from "vue";
import { IconArrowUpRight, IconBuildingCommunity, IconLogout, IconRefresh, IconUserCircle, IconX } from "@tabler/icons-vue";
import { tenantLabels } from "@coda/identity/types";
import { api, ApiError } from "./api";
import { loadBoard, owner, saveBoard, type Board } from "./board";
import type { Account, Model, Site } from "./types";
import { webMediaClient, type WebMediaClient } from "./canvasHost";
import canvasBoard from "./canvasBoard.vue";

const editor = ref<InstanceType<typeof canvasBoard>>();
const loginDialog = ref<HTMLDialogElement>();
const board = shallowRef<Board>();
const key = ref("");
const sites = shallowRef<Site[]>([]);
const loadingSites = ref(false);
const platformNames = { ...tenantLabels, coda: "Coda", siteB: "PeachCode" };
// 未开放的租户只显示状态。登录按钮与提交参数均取自 SSO 发布的列表。
const unavailablePartners = computed(() => {
  if (!sites.value.length) return [];
  return Object.entries(platformNames)
    .filter(([tenant]) => tenant !== "coda" && !sites.value.some(site => site.tenant === tenant))
    .map(([, label]) => label);
});
const account = shallowRef<Account | null>(null);
const platform = computed(() => {
  const tenant = account.value?.tenant;
  if (tenant) return sites.value.find(item => item.tenant === tenant)?.label ?? platformNames[tenant];
});
const media = shallowRef<WebMediaClient>();
const models = shallowRef<Model[]>([]);
const busy = ref(false);
const hasGuestNodes = ref(false);
const carry = ref(false);
const message = ref("");
const loginMessage = ref("");
const siteError = ref(false);
const loadingModels = ref(false);
const identityChannel = new BroadcastChannel("codaCanvasAccount");

function warn(reason: unknown) {
  message.value = reason instanceof Error ? reason.message : String(reason);
}

async function loadSites() {
  if (loadingSites.value) return;
  loadingSites.value = true;
  sites.value = [];
  siteError.value = false;
  loginMessage.value = "";
  try { sites.value = await api<Site[]>("cloud/auth/sites"); }
  catch {
    siteError.value = true;
    loginMessage.value = "登录服务暂时不可用";
  } finally {
    loadingSites.value = false;
  }
}

function openLogin() {
  hasGuestNodes.value = !account.value && !!editor.value?.hasNodes();
  carry.value = false;
  loginDialog.value?.showModal();
  void loadSites();
}

async function identityChange(change: () => Promise<void>) {
  if (busy.value) return;
  busy.value = true;
  loginMessage.value = "";
  try {
    await navigator.locks.request("codaCanvasAccount", change);
  } catch (cause) {
    loginMessage.value = cause instanceof Error ? cause.message : "账号切换失败";
    if (!loginDialog.value?.open) warn(cause);
  } finally {
    busy.value = false;
  }
}

function login(site: Site) {
  return identityChange(async () => {
    await editor.value?.flush();
    const url = await api<string>("cloud/auth/login", null, { tenant: site.tenant });
    if (carry.value && hasGuestNodes.value) sessionStorage.setItem("copyGuest", "yes");
    else sessionStorage.removeItem("copyGuest");
    location.assign(url);
  });
}

function leave() {
  return identityChange(async () => {
    try {
      await editor.value?.flush();
    } catch {
      if (!window.confirm("本地修改尚未保存，继续退出可能丢失这些修改。仍要退出吗？")) return;
    }
    try {
      await api("cloud/auth/logout", account.value, {});
    } finally {
      identityChannel.postMessage("changed");
      await updateAccount();
    }
  });
}

async function copyGuest(saved: Board, next: string) {
  const guest = await loadBoard(owner(null));
  if (!guest.nodes.length) return;
  const offset = saved.nodes.length
    ? Math.max(...saved.nodes.map(item => item.position.x)) + 400 - Math.min(...guest.nodes.map(item => item.position.x))
    : 0;
  if (!saved.nodes.length) saved.viewport = guest.viewport;
  const ids = new Map(guest.nodes.map(node => [node.id, crypto.randomUUID()]));
  for (const node of guest.nodes) {
    node.id = ids.get(node.id)!;
    node.position.x += offset;
    node.data!.serial = saved.nextSerial++;
    saved.nodes.push(node);
  }
  for (const edge of guest.edges) {
    saved.edges.push({ id: crypto.randomUUID(), source: ids.get(edge.source)!, target: ids.get(edge.target)! });
  }
  await saveBoard(next, saved);
  saved.revision++;
}

let revision = 0;
const pendingBoards = new Map<string, Board>();

function forgetSnapshot(savedKey: string, savedRevision: number) {
  const pending = pendingBoards.get(savedKey);
  if (pending && pending.revision < savedRevision) pendingBoards.delete(savedKey);
}

function detach() {
  const previous = editor.value;
  const previousKey = key.value;
  account.value = null;
  board.value = undefined;
  media.value = undefined;
  models.value = [];
  key.value = "";
  loginDialog.value?.close();
  if (!previous) return Promise.resolve();
  const snapshot = previous.snapshot();
  return previous.flush().catch(cause => {
    pendingBoards.set(previousKey, snapshot);
    warn(cause);
  });
}

async function showBoard(user: Account | null, ticket: number, importGuest: boolean) {
  const next = owner(user);
  if (ticket !== revision || (key.value === next && board.value)) return;
  if (board.value) await detach();
  if (ticket !== revision) return;
  const saved = pendingBoards.get(next) ?? await loadBoard(next);
  if (ticket !== revision) return;
  if (user && importGuest) await copyGuest(saved, next);
  if (ticket !== revision) return;
  account.value = user;
  key.value = next;
  board.value = saved;
  if (pendingBoards.has(next)) warn("上次的修改尚未保存，请保留当前内容");
  loadingModels.value = !!user;
  if (user) {
    try {
      media.value = webMediaClient(user);
      const items = await media.value.listModels();
      if (ticket === revision) models.value = items;
    } catch (cause) {
      if (ticket === revision) warn(cause);
    } finally {
      if (ticket === revision) loadingModels.value = false;
    }
  }
}

async function updateAccount(importGuest = false) {
  const ticket = ++revision;
  const flushed = account.value ? detach() : Promise.resolve();
  let user: Account | null = null;
  try {
    user = await api<Account | null>("cloud/auth/me");
  } catch (cause) {
    if (ticket === revision) warn(cause instanceof ApiError && cause.status === 401 ? "请重新登录" : "账号暂不可用，当前为访客画布");
  }
  await flushed;
  if (ticket !== revision) return;
  await showBoard(user, ++revision, importGuest).catch(warn);
}

onMounted(() => {
  const importGuest = location.hash === "#signedIn" && sessionStorage.getItem("copyGuest") === "yes";
  sessionStorage.removeItem("copyGuest");
  if (location.hash === "#signedIn") identityChannel.postMessage("changed");
  if (location.hash === "#loginFailed") warn("登录未完成，请重新选择账号");
  history.replaceState(null, "", "/");
  identityChannel.onmessage = () => void updateAccount();
  window.addEventListener("identityChanged", () => void updateAccount());
  window.addEventListener("beforeunload", event => {
    if (pendingBoards.size) {
      event.preventDefault();
      event.returnValue = true;
    }
  });
  window.addEventListener("online", () => { if (!account.value) void updateAccount(); });
  window.addEventListener("pageshow", event => { if (event.persisted) void updateAccount(); });
  void updateAccount(importGuest);
  const initial = revision;
  window.setTimeout(() => {
    if (!board.value && !key.value && initial === revision) void showBoard(null, initial, false).catch(warn);
  }, 700);
});
</script>
