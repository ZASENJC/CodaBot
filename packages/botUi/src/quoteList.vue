<template>
  <div v-if="parsed" class="userQuoteList" aria-label="引用回复">
    <div
      v-for="(quoteItem, qIndex) in parsed.quotes"
      :key="qIndex"
      class="userQuoteCard">
      <div class="userQuoteSource">
        <span v-if="parsed.quotes.length > 1" class="userQuoteIndex tabularNums">#{{ qIndex + 1 }}</span>
        <div class="userQuoteBody">
          <p
            class="userQuoteText"
            :class="{ expanded: expanded.has(`${messageId}:${qIndex}`) }">
            {{ quoteItem.text }}
          </p>
          <button
            v-if="isLongQuoteText(quoteItem.text)"
            type="button"
            class="userQuoteToggle"
            data-quote-skip="1"
            :aria-expanded="expanded.has(`${messageId}:${qIndex}`)"
            @click="emit('toggle', `${messageId}:${qIndex}`, $event)">
            {{ expanded.has(`${messageId}:${qIndex}`) ? "收起" : "展开" }}
          </button>
        </div>
      </div>
      <div v-if="quoteItem.reply" class="userQuoteReply">
        <icon-corner-down-right :size="13" class="userQuoteReplyIcon" aria-hidden="true" />
        <span class="userQuoteReplyText">{{ quoteItem.reply }}</span>
      </div>
    </div>
  </div>
  <slot v-if="!parsed || parsed.body" :body="parsed?.body ?? content" />
</template>

<script setup lang="ts">
import { computed } from "vue";
import { IconCornerDownRight } from "@tabler/icons-vue";
import { isLongQuoteText, splitLeadingQuotes } from "./quoteReply";

const props = defineProps<{
  content: string;
  messageId: string;
  allowEmptyBody: boolean;
  expanded: ReadonlySet<string>;
}>();
const emit = defineEmits<{ toggle: [key: string, event: MouseEvent] }>();

// 展开状态归列表，虚拟行卸载后仍可恢复。带引用标记的消息交回宿主渲染。
const parsed = computed(() => {
  const result = splitLeadingQuotes(props.content, props.allowEmptyBody);
  if (result?.quotes.some(quote => quote.text.includes("{{mention:") || quote.reply?.includes("{{mention:"))) return null;
  return result;
});
</script>

<style scoped lang="scss">
.userQuoteList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace6);
  margin-bottom: var(--uiSpace6);

  &:last-child {
    margin-bottom: 0;
  }
}

.userQuoteCard {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace4);
  padding: var(--uiSpace6) var(--uiSpace8);
  border-radius: var(--uiRadiusSm);
  background: var(--uiFillSubtle);
}

.userQuoteSource {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace6);
  min-width: 0;
  padding-left: var(--uiSpace8);
  border-left: 2px solid var(--uiBorderControl);
}

.userQuoteIndex {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex-shrink: 0;
  min-width: 20px;
  height: 18px;
  padding: 0 var(--uiSpace4);
  border-radius: var(--uiRadiusFull);
  background: var(--uiBrandTint);
  color: var(--uiBrandText);
  font-size: var(--uiFontCaption);
  font-weight: 600;
}

.userQuoteBody {
  display: flex;
  flex: 1;
  flex-direction: column;
  align-items: flex-start;
  gap: var(--uiSpace2);
  min-width: 0;
}

.userQuoteText {
  display: -webkit-box;
  margin: 0;
  overflow: hidden;
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  -webkit-box-orient: vertical;
  -webkit-line-clamp: 3;

  &.expanded {
    display: block;
    -webkit-line-clamp: unset;
  }
}

.userQuoteToggle {
  padding: 0 var(--uiSpace4);
  border: 0;
  border-radius: var(--uiRadiusSm);
  background: transparent;
  color: var(--uiTextTertiary);
  font: inherit;
  font-size: var(--uiFontCaption);
  line-height: var(--uiLineCaption);
  cursor: pointer;
  user-select: none;

  &:hover {
    color: var(--uiTextPrimary);
  }

  &:focus-visible {
    outline: none;
    background: var(--uiFocusPlate);
    color: var(--uiTextPrimary);
  }
}

.userQuoteReply {
  display: flex;
  align-items: flex-start;
  gap: var(--uiSpace6);
  padding-top: var(--uiSpace4);
  border-top: 1px solid var(--uiBorderSubtle);
  color: var(--uiTextPrimary);
  font-size: var(--uiFontBodySm);
  line-height: var(--uiLineBodySm);
}

.userQuoteReplyIcon {
  flex-shrink: 0;
  margin-top: 3px;
  color: var(--uiBrandText);
}

.userQuoteReplyText {
  flex: 1;
  min-width: 0;
  white-space: pre-wrap;
  word-break: break-word;
}
</style>
