<template>
  <div class="messageMarkdown">
    <markdown
      v-for="(chunk, index) in chunks"
      :key="index"
      v-memo="[chunk, streaming, index === chunks.length - 1, definitionState.signature, codeOptions, renderContext, markdownComponents, nodeRenderers, markdownLocale, preview, touchInput]"
      class="markdownChunk"
      :class="{ isStreamingChunk: streaming && index === chunks.length - 1 }"
      :content="chunk"
      :mode="streaming && index === chunks.length - 1 ? 'streaming' : 'static'"
      :enableAnimate="false"
      :shikiOptions="shikiOptions"
      :codeOptions="codeOptions"
      :controls="markdownControls"
      :previewers="preview ? undefined : false"
      :uiOptions="{ hideTooltip: touchInput }"
      :linkOptions="{ safetyCheck: false }"
      :cdnOptions="cdnOptions"
      :components="markdownComponents"
      :nodeRenderers="nodeRenderers"
      :postnormalize="resolveImageReferences"
      :parseMarkdownIntoBlocks="splitMarkdownBlocks"
      :locale="markdownLocale" />
  </div>
</template>

<script setup lang="ts">
import { computed } from "vue";
import { Markdown, parseMarkdownIntoBlocks } from "vue-stream-markdown";
import type { CodeOptions, ControlsConfig, LocaleConfig, NodeRenderers, ShikiOptions, UIComponents } from "vue-stream-markdown";
import { MarkdownAstParser, postnormalize, type DefinitionNode, type ParsedNode, type SyntaxTree } from "@markmend/ast";
import { translate } from "@coda/i18n/vue";
import "vue-stream-markdown/index.css";
import "vue-stream-markdown/theme.css";
import "katex/dist/katex.min.css";
import { createMarkdownBlocks } from "./markdownBlocks";

// 文件、图片与链接的处理由调用方提供。资源作用域改变时，已稳定的分块也要重绘。
const { content, streaming = false } = defineProps<{
  content: string;
  streaming?: boolean;
  codeOptions?: CodeOptions;
  markdownLocale: LocaleConfig;
  touchInput: boolean;
  preview: boolean;
  markdownComponents: Partial<UIComponents>;
  nodeRenderers: NodeRenderers;
  renderContext: object;
}>();
const shikiOptions: ShikiOptions = { theme: ["github-light", "github-dark"] };
const cdnOptions = { shiki: false, katex: false } as const;
const markdownControls: ControlsConfig = {
  code: {
    customize: controls => controls.map(control => {
      if (control.key !== "collapse") return control;
      // vue-stream-markdown 1.1.0 的公开控件只在箭头样式中提供折叠状态；保留原事件与其他控件。
      const expanded = control.iconStyle?.transform !== "rotate(180deg)";
      return { ...control, name: translate(expanded ? "折叠" : "展开"), "aria-expanded": expanded };
    }),
  },
};
const splitContent = createMarkdownBlocks();
const blocks = computed(() => splitContent(content, streaming));
let definitionParser: MarkdownAstParser | undefined;
function definitionNodes(value: string) {
  definitionParser ??= new MarkdownAstParser({ mode: "static" });
  return definitionParser.markdownToAst(value).children;
}
function collectDefinitions(nodes: ParsedNode[], target: Map<string, DefinitionNode>) {
  for (const node of nodes) {
    if (node.type === "definition" && !target.has(node.identifier)) target.set(node.identifier, node);
    if ("children" in node) collectDefinitions(node.children, target);
  }
}
const isDefinition = (block: string) => /^ {0,3}\[(?!\^)[^\]\n]+\]:/.test(block)
  && definitionNodes(block).every(node => node.type === "definition");
// 引用定義可跨行，但不能跨空行。保留完整前文給 AST 判斷巢狀作用域；最後一項定義後新增正文時，沿用同一份定義表。
const definitionSource = computed(() => {
  const last = content.lastIndexOf("]:");
  if (last < 0) return "";
  const boundary = content.indexOf("\n\n", last + 2);
  return boundary < 0 ? content : content.slice(0, boundary + 2);
});
const parsedDefinitions = computed(() => {
  const map = new Map<string, DefinitionNode>();
  if (definitionSource.value) collectDefinitions(definitionNodes(definitionSource.value), map);
  return map;
});
const definitionState = computed(() => {
  const map = new Map(parsedDefinitions.value);
  if (map.size && streaming && definitionSource.value === content && !/\n\s*$/.test(content)) {
    const tailBlock = blocks.value.at(-1) ?? "";
    if (tailBlock.includes("]:")) {
      const tailDefinitions = new Map<string, DefinitionNode>();
      collectDefinitions(definitionNodes(tailBlock), tailDefinitions);
      const lastIdentifier = [...tailDefinitions.keys()].at(-1);
      // 流式末尾尚未换行的定义可能只输出到目录前缀，暂不发布到定义表，待换行或流式结束后一次性解析。
      if (lastIdentifier) map.delete(lastIdentifier);
    }
  }
  if (!map.size) return { map, header: "", signature: "" };
  const lines: string[] = [];
  const sigParts: string[] = [];
  for (const [id, def] of map) {
    const safeUrl = def.url.replace(/[<>\\\r\n]/g, "");
    lines.push(`[${id}]: <${safeUrl}>`);
    sigParts.push(`${id}=${def.url}`);
  }
  return { map, header: lines.join("\n\n"), signature: sigParts.join("|") };
});
const definitions = computed(() => definitionState.value.header);
// 帶定義的組保留完整 Markdown 語法上下文（包括區塊公式）；不能用外層分塊器代替 AST。
const splitMarkdownBlocks = (value: string) => definitions.value ? [value] : parseMarkdownIntoBlocks(value);

function resolveImageReferences(tree: SyntaxTree) {
  const imageDefinitions = new Map<string, DefinitionNode>(definitionState.value.map);
  if (!streaming) collectDefinitions(tree.children, imageDefinitions);
  function resolve(nodes: ParsedNode[]) {
    for (const [index, node] of nodes.entries()) {
      if (node.type === "imageReference") {
        const definition = imageDefinitions.get(node.identifier);
        if (definition) {
          nodes[index] = {
            type: "image",
            alt: node.alt,
            title: definition.title,
            url: definition.url,
            loading: Boolean(node.loading || definition.loading),
          };
        }
      }
      if ("children" in node) resolve(node.children);
    }
  }
  tree = postnormalize(tree);
  resolve(tree.children);
  return tree;
}

const chunks = computed(() => {
  if (blocks.value.length < 2 && !definitions.value) return blocks.value;
  const groups: string[] = [];
  let current = "";
  // ACT: 不拆语法块，稳定组不重渲染；单个语法块仍完整交给库处理。
  for (const block of blocks.value) {
    if (isDefinition(block)) continue;
    if (current && current.length + block.length > 8192) {
      groups.push(current);
      current = "";
    }
    current += block;
  }
  if (current) groups.push(current);
  // 定义放在组前，避免落入末尾尚未闭合的代码块。
  return definitions.value ? groups.map(group => `${definitions.value}\n\n${group}`) : groups;
});
</script>

<style scoped lang="scss">
.messageMarkdown {
  min-width: 0;

  // 虚拟消息行通过 transform 定位；sticky 工具栏会随外层滚动滑入代码正文。
  // 让工具栏留在代码块顶部，同时保留内部按钮的绝对定位参照。
  :deep([data-stream-markdown="code-block-header"]) {
    position: relative;
    top: auto;
  }

  // 会话内表格：不压成超窄竖条，保持自然列宽并允许左右滑动；虚拟消息行经 transform 定位，工具栏与代码块一致固定在表格上方右上角，避免随滚动滑入单元格。
  :deep([data-stream-markdown="table-wrapper"]) {
    position: relative;
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: var(--uiSpace6);
    width: 100%;
    max-width: 100%;
  }

  :deep([data-stream-markdown="table-wrapper"] > [data-stream-markdown="table-controls"]) {
    position: relative;
    top: auto;
    z-index: 3;
    align-self: flex-end;
    width: auto;
    padding: var(--uiSpace2) var(--uiSpace4);
    border-radius: var(--uiRadiusFull);
    background: var(--uiMaterialGlass);
    -webkit-backdrop-filter: blur(12px) saturate(160%);
    backdrop-filter: blur(12px) saturate(160%);
    box-shadow: var(--uiShadowFloat);
  }

  :deep([data-stream-markdown="table-inner-wrapper"]) {
    width: 100%;
    max-width: 100%;
    max-height: min(56vh, 440px);
    overflow-x: auto;
    overflow-y: auto;
    border-radius: var(--uiRadiusSm);

    table {
      width: max-content;
      min-width: 100%;
      border-collapse: collapse;
    }

    th {
      white-space: nowrap;
      position: sticky;
      top: 0;
      z-index: 1;
      background: var(--uiBgSurface);
    }

    td {
      min-width: 120px;
      max-width: 320px;
      white-space: normal;
      word-break: break-word;
      vertical-align: top;
    }

    th:first-child,
    td:first-child {
      min-width: 44px;
    }
  }

  .markdownChunk {
    --background: var(--uiBgSurface);
    --foreground: var(--uiTextPrimary);
    --muted: var(--uiFillSubtle);
    --muted-foreground: var(--uiTextSecondary);
    --border: var(--uiBorderSubtle);
    --primary: var(--uiBrandText);
    font-size: inherit;
    line-height: inherit;

    & + .markdownChunk {
      margin-top: var(--uiSpace12);
    }

    // 流式末尾新到达块 120ms 柔和渐显，停止生成后类移除立即定格（§9.4）。
    &.isStreamingChunk :deep(> :last-child) {
      animation: markdownBlockReveal 120ms var(--uiEaseOutExpo) backwards;
    }
  }

  // 设计规范 §11.1 link：主文字 + 35% 下划线，悬停下划线加深，键盘焦点叠品牌色 16% 底板。
  :deep(.markdownExternalLink),
  :deep(.markdownFileLink) {
    color: inherit;
    text-decoration: underline;
    text-decoration-color: color-mix(in srgb, currentColor 35%, transparent);
    text-decoration-thickness: 1px;
    text-underline-offset: 3px;
    overflow-wrap: anywhere;
    cursor: pointer;
    transition: text-decoration-color var(--uiDurationFast) var(--uiEaseStandard);

    &:hover { text-decoration-color: currentColor; }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); border-radius: var(--uiRadiusSm); }
  }

  :deep(.markdownLinkLoading) {
    color: var(--uiTextSecondary);
    overflow-wrap: anywhere;
  }
}

@keyframes markdownBlockReveal {
  from { opacity: 0; }
  to { opacity: 1; }
}

@media (prefers-reduced-motion: reduce) {
  .messageMarkdown .markdownChunk.isStreamingChunk :deep(> :last-child) {
    animation: none;
  }
}
</style>
