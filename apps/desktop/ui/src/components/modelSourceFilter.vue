<template>
  <div class="modelSourceFilter" role="group" aria-label="按来源筛选">
    <selectBox
      :modelValue="site"
      :ariaLabel="'模型站点，' + siteName"
      :title="siteName"
      popperClass="modelFilterPopper"
      @change="chooseSite">
      <template #prefix><icon-world :size="16" aria-hidden="true" /></template>
      <selectOption value="" label="全部来源" />
      <selectOption v-for="item in sites" :key="item.id" :value="item.id" :label="item.name" :disabled="item.unavailable" />
    </selectBox>
    <selectBox
      v-if="accounts.length"
      class="accountSelect"
      :modelValue="account"
      :ariaLabel="'站点账号，' + accountName"
      :title="accountName"
      popperClass="modelFilterPopper"
      @change="account = String($event)">
      <template #prefix><icon-user :size="16" aria-hidden="true" /></template>
      <template #label>
        <span class="accountCaption" :class="{ unavailable: currentAccount?.unavailable }">
          <bdi>{{ selected.name }}</bdi><code v-if="selected.code">{{ compactCode(selected.code) }}</code>
        </span>
      </template>
      <selectOption value="" label="全部账号" />
      <selectOption v-for="{ item, label } in choices" :key="item.id" :value="item.id" :label="item.name" :disabled="item.unavailable">
        <span class="accountCaption" :class="{ longCode: label.code.length > 8 }" :title="item.name">
          <bdi>{{ label.name }}</bdi><code v-if="label.code">{{ label.code }}</code>
        </span>
      </selectOption>
    </selectBox>
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconUser, IconWorld } from "@tabler/icons-vue";
import selectBox from "@coda/ui/selectBox";
import selectOption from "@coda/ui/selectOption";
import { accountParts, compactCode, type SourceOption } from "@/lib/modelSources";

const props = defineProps<{ sites: SourceOption[]; accounts: SourceOption[] }>();
const site = defineModel<string>("site", { required: true });
const account = defineModel<string>("account", { required: true });
const siteName = computed(() => props.sites.find(item => item.id === site.value)?.name || "全部来源");
const currentAccount = computed(() => props.accounts.find(item => item.id === account.value));
const accountName = computed(() => currentAccount.value?.name || "全部账号");
const selected = computed(() => accountParts(accountName.value));
const choices = computed(() => props.accounts.map(item => ({ item, label: accountParts(item.name) })));

function chooseSite(value: string | boolean | number) {
  site.value = String(value);
  account.value = "";
}
</script>

<style scoped lang="scss">
.modelSourceFilter {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  min-width: 0;
  padding: var(--uiSpace6);

  > * { flex: 1 1 0; }
  .accountSelect { flex-grow: 1.38; }

  &:has(.accountSelect) :deep(.selectTrigger) {
    padding-inline: var(--uiSpace10) var(--uiSpace8);
    gap: var(--uiSpace4);
    font-size: var(--uiFontBodySm);
    @media (max-width: 340px) { .selectPrefix { display: none; } }
  }
}

.accountCaption {
  display: flex;
  align-items: center;
  gap: var(--uiSpace6);
  min-width: 0;
  width: 100%;
  &.unavailable { color: var(--uiWarningText); }
  &.longCode {
    align-items: start;
    flex-direction: column;
    gap: var(--uiSpace2);
    padding-block: var(--uiSpace4);
    bdi { max-width: 100%; }
    code { white-space: normal; overflow-wrap: anywhere; max-width: 100%; }
  }
  bdi {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  code {
    flex: none;
    color: var(--uiTextSecondary);
    font: var(--uiFontLabel)/var(--uiLineLabel) var(--uiFontMono);
    font-variant-numeric: tabular-nums slashed-zero;
  }
}
</style>

<style lang="scss">
.modelFilterPopper {
  min-width: min(224px, calc(100vw - 24px)) !important;
  max-width: min(320px, calc(100vw - 24px)) !important;
}
</style>
