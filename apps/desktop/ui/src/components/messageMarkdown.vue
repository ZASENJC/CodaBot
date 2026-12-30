<template>
  <markdownContent
    :content="content"
    :streaming="streaming"
    :codeOptions="codeOptions"
    :markdownLocale="markdownLocale"
    :touchInput="touchInput"
    :preview="localFiles && remoteImages"
    :markdownComponents="markdownComponents"
    :nodeRenderers="nodeRenderers"
    :renderContext="renderContext" />
</template>

<script setup lang="ts">
import markdownContent from "@coda/bot-ui/messageMarkdown";
import { NodeList, type CodeOptions, type ImageNodeRendererProps, type LinkNodeRendererProps } from "vue-stream-markdown";
import axios from "axios";
import { computed, h } from "vue";
import { toast } from "@/components/ui/toast";
import markdownOverlays from "./markdownOverlays";
import markdownImage from "./markdownImage.vue";
import workspaceMedia from "./workspaceMedia.vue";
import chatImage from "./bot/chatImage.vue";
import { useAgentScope } from "@/components/agent/scope";
import { fileDataset, openDialogFile, parseMarkdownLink, resolveDialogFile, type ResolvedDialogFile } from "@/lib/codaFiles";
import { markdownLocale } from "@/lib/i18n";
import { touchInput } from "@/lib/viewport";
import { isMediaFile } from "@/lib/workspaceFiles";

const { content, streaming = false, codeOptions, directory, workspace, storeId, generatedImage, remoteImages = true, localFiles = true } = defineProps<{
  content: string;
  streaming?: boolean;
  codeOptions?: CodeOptions;
  directory?: string;
  workspace?: string;
  storeId?: string;
  generatedImage?: string;
  /** 为 false 时远程图片只显示为链接：不自动下载、不写进工程目录，也不预览图片后缀的网址（用于外部 ACP 内核等不可信来源的正文）。 */
  remoteImages?: boolean;
  /** 为 false 时禁用本地/工作区/UNC/file:// 文件解析与打开（用于外部新闻资讯等不可信内容）。 */
  localFiles?: boolean;
}>();
const scope = useAgentScope();
const markdownComponents = computed(() => (localFiles ? { ...markdownOverlays, Image: chatImage } : markdownOverlays));
const effectiveDirectory = computed(() => (localFiles ? (directory ?? scope.directory()) : ""));
const effectiveWorkspace = computed(() => (localFiles ? (workspace ?? (storeId !== undefined ? undefined : scope.workspace?.())) : undefined));
const effectiveStoreId = computed(() => (localFiles ? (storeId ?? scope.storeId?.()) : undefined));
const renderContext = computed(() => ({
  directory: effectiveDirectory.value,
  workspace: effectiveWorkspace.value,
  storeId: effectiveStoreId.value,
  localFiles, remoteImages, generatedImage,
}));
const isRemoteUrl = (url: string) => /^(?:https?:)?\/\//i.test(url);
const renderImage = (image: ImageNodeRendererProps) => {
  const url = image.node.url ?? "";
  if ((!localFiles && !isRemoteUrl(url)) || ((!remoteImages || !localFiles) && (isRemoteUrl(url) || !effectiveDirectory.value))) {
    const label = image.node.alt || url;
    if (!isRemoteUrl(url)) return h("span", { class: "markdownLinkPlain" }, label);
    return h("a", {
      href: url.startsWith("//") ? `https:${url}` : url,
      target: "_blank",
      rel: "noopener noreferrer",
      class: "markdownExternalLink",
      title: url,
    }, label);
  }
  return h(markdownImage, {
    image,
    directory: effectiveDirectory.value!,
    workspace: effectiveWorkspace.value,
    storeId: effectiveStoreId.value,
    streaming,
    generatedImage,
  });
};
// 关掉远程图片或禁用本地文件时始终接管图片渲染，没有工程目录也不落到默认的 <img> 直接加载。
const nodeRenderers = computed(() => ({
  link: renderLink,
  ...(effectiveDirectory.value || !remoteImages || !localFiles ? { image: renderImage } : {}),
}));

function renderLinkChildren(link: LinkNodeRendererProps) {
  return h(NodeList, {
    markdownParser: link.markdownParser,
    nodeRenderers: link.nodeRenderers,
    blocks: link.blocks,
    blockIndex: link.blockIndex,
    deep: link.deep + 1,
    nodeKey: link.nodeKey,
    parentNode: link.node,
    nodes: link.node.children,
    hideCaret: link.hideCaret,
  });
}

async function handleOpenLocalFile(target: ResolvedDialogFile) {
  if (scope.previewDocument?.(target)) return;
  try {
    await openDialogFile(target);
  } catch (error) {
    const message = axios.isAxiosError<{ message?: string }>(error)
      ? error.response?.data?.message || "无法打开此文件"
      : error instanceof Error && error.message ? error.message : "无法打开此文件";
    toast.error(message);
  }
}

function renderLink(link: LinkNodeRendererProps) {
  const isLoading = Boolean(link.node.loading) || (streaming && link.markdownParser.hasLoadingNode([link.node]));
  const children = renderLinkChildren(link);
  if (isLoading || !link.node.url) {
    return h("span", { class: "markdownLinkLoading" }, [children]);
  }

  const parsed = parseMarkdownLink(link.node.url);
  if (parsed.kind === "local") {
    if (!localFiles) {
      return h("span", { class: "markdownLinkPlain", "data-link-href": link.node.url }, [children]);
    }
    const resolved = resolveDialogFile(parsed.path, {
      directory: effectiveDirectory.value,
      workspace: effectiveWorkspace.value,
      storeId: effectiveStoreId.value,
    });
    if (resolved && isMediaFile(parsed.path)) {
      return h(workspaceMedia, {
        path: resolved.path,
        directory: resolved.directory,
        fallbackDirectory: resolved.fallbackDirectory,
        fallbackPath: resolved.fallbackPath,
        absolutePath: resolved.absolutePath,
      });
    }
    if (resolved) {
      return h(
        "a",
        {
          role: "button",
          tabindex: 0,
          class: "markdownFileLink",
          title: resolved.absolutePath,
          ...fileDataset(resolved),
          onClick: (event: MouseEvent) => {
            event.preventDefault();
            void handleOpenLocalFile(resolved);
          },
          onKeydown: (event: KeyboardEvent) => {
            if (event.key === "Enter" || event.key === " ") {
              event.preventDefault();
              void handleOpenLocalFile(resolved);
            }
          },
        },
        [children],
      );
    }
    return h("span", { class: "markdownLinkPlain" }, [children]);
  }

  if (parsed.kind === "hash") {
    return h("a", { href: parsed.href, class: "markdownExternalLink" }, [children]);
  }

  if (parsed.kind === "external") {
    const anchor = h(
      "a",
      {
        href: parsed.href,
        target: "_blank",
        rel: "noopener noreferrer",
        class: "markdownExternalLink",
      },
      [children],
    );
    let url: URL;
    try { url = new URL(parsed.href); }
    catch { return anchor; }
    // ACT: 只预览带图片后缀的纯文字链接；普通网页和已含缩略图的链接保持原样。
    if (
      !remoteImages
      || !effectiveDirectory.value
      || !/^https?:$/.test(url.protocol)
      || !/\.(?:png|jpe?g|webp|gif|avif|bmp)$/i.test(url.pathname)
      || !link.node.children.every(node => node.type === "text")
    ) {
      return anchor;
    }
    return h("span", { class: "imageLink" }, [anchor, h("br"), renderImage({
      ...link, nodeKey: `${link.nodeKey}:image`,
      node: { type: "image", url: url.href, alt: "网络图片", loading: isLoading },
    })]);
  }

  return h("span", { class: "markdownLinkPlain" }, [children]);
}
</script>

<style lang="scss">
.markdownModalOverlay {
  --background: var(--uiBgElevated);
  --foreground: var(--uiTextPrimary);
  --muted: var(--uiFillSubtle);
  --muted-foreground: var(--uiTextSecondary);
  --border: var(--uiBorderSubtle);
  --primary: var(--uiBrandText);
  position: fixed;
  inset: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  padding:
    max(var(--uiSpace24), var(--windowInsetTop, 0px), calc(env(safe-area-inset-top, 0px) + var(--uiSpace12)))
    var(--uiSpace24)
    max(var(--uiSpace24), calc(env(safe-area-inset-bottom, 0px) + var(--uiSpace12)));
  background: var(--uiScrim);
  box-sizing: border-box;

  .markdownModalPanel {
    display: flex;
    flex-direction: column;
    width: min(92vw, 1080px);
    max-height: min(84vh, 760px);
    border-radius: var(--uiRadiusLg);
    background: var(--uiBgElevated);
    color: var(--uiTextPrimary);
    box-shadow: var(--uiShadowModal);
    overflow: hidden;

    .markdownModalHeader {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace12);
      flex-shrink: 0;
      height: 44px;
      padding: 0 var(--uiSpace16);
      border-bottom: 1px solid var(--uiBorderSubtle);
      color: var(--uiTextSecondary);

      .markdownModalTitle {
        font-size: var(--uiFontTitleSm);
        line-height: var(--uiLineTitleSm);
        font-weight: 600;
        color: var(--uiTextPrimary);
      }

      .markdownModalActions {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace4);
        margin-left: auto;
      }
    }

    .markdownModalBody {
      flex: 1;
      min-height: 0;
      overflow: auto;

      [data-stream-markdown="table-fullscreen"] {
        padding: var(--uiSpace16);
        height: auto;
        min-height: 100%;
        box-sizing: border-box;

        table {
          width: max-content;
          min-width: 100%;
          border-collapse: collapse;
          font-size: var(--uiFontBodySm);
          line-height: var(--uiLineBodySm);
        }

        th {
          white-space: nowrap;
          padding: var(--uiSpace8) var(--uiSpace12);
          background: var(--uiBgElevated);
          border-bottom: 1.5px solid var(--uiBorderDefault);
          color: var(--uiTextSecondary);
          font-weight: 600;
          text-align: left;
        }

        td {
          padding: var(--uiSpace8) var(--uiSpace12);
          border-bottom: 1px solid var(--uiBorderSubtle);
          max-width: 360px;
          vertical-align: top;
        }
      }
    }
  }
}

.markdownModalFade-enter-active,
.markdownModalFade-leave-active {
  transition: opacity var(--uiDurationBase) var(--uiEaseStandard);

  .markdownModalPanel {
    transition: transform var(--uiDurationBase) var(--uiEaseOutExpo);
  }
}

.markdownModalFade-enter-from,
.markdownModalFade-leave-to {
  opacity: 0;

  .markdownModalPanel {
    transform: scale(0.96);
  }
}

@media (prefers-reduced-motion: reduce) {
  .markdownModalFade-enter-active,
  .markdownModalFade-leave-active,
  .markdownModalFade-enter-active .markdownModalPanel,
  .markdownModalFade-leave-active .markdownModalPanel {
    transition: none;
  }
}
</style>
