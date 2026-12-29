import { initCanvas } from "./canvas";
import { initChat } from "./chat";
import { initDownloads } from "./downloads";
import { currentLocale, initLangSwitch } from "./locale";
import { onceVisible, reducedMotion } from "./motion";
import GlyphTide from "../vendor/glyphTide.js";

const copiedMs = 1600;

const copyFeedback = {
  zh: { ok: "已复制", fail: "请手动复制" },
  en: { ok: "Copied", fail: "Copy manually" },
} as const;

function initNavigation(): void {
  const nav = document.querySelector<HTMLElement>(".siteNav");
  const toggle = nav?.querySelector<HTMLButtonElement>(".navToggle");
  if (!nav || !toggle) return;

  toggle.addEventListener("click", () => {
    toggle.ariaExpanded = String(toggle.ariaExpanded !== "true");
  });
  document.addEventListener("click", event => {
    if (!toggle.contains(event.target as Node)) toggle.ariaExpanded = "false";
  });
  nav.addEventListener("focusout", event => {
    if (event.relatedTarget instanceof Node && !nav.contains(event.relatedTarget)) toggle.ariaExpanded = "false";
  });
  nav.addEventListener("keydown", event => {
    if (event.key === "Escape" && toggle.ariaExpanded === "true") {
      toggle.ariaExpanded = "false";
      toggle.focus();
    }
  });

  const sections = document.querySelectorAll<HTMLElement>("main > section[id]");
  const links = nav.querySelectorAll<HTMLAnchorElement>('a[href^="#"]');
  let active = "";
  const update = () => {
    nav.classList.toggle("scrolled", window.scrollY > 0);
    let current = "";
    for (const section of sections) {
      if (section.getBoundingClientRect().top > window.innerHeight * 0.35) break;
      current = "#" + section.id;
    }
    if (window.innerHeight + window.scrollY >= document.documentElement.scrollHeight - 1) current = "#community";
    if (active === current) return;
    active = current;
    for (const link of links) {
      if (link.hash === current) link.setAttribute("aria-current", "location");
      else link.removeAttribute("aria-current");
    }
  };
  update();
  window.addEventListener("scroll", update, { passive: true });
  window.addEventListener("resize", update);
}

// 仅在可悬停的线稿范围内采样字符，关闭背景风场。触屏和减弱动效直接使用原图。
function initTide(): void {
  const portrait = document.querySelector<HTMLElement>(".portrait");
  if (!portrait || reducedMotion() || !matchMedia("(hover: hover) and (pointer: fine)").matches) return;
  const tide = GlyphTide.mount(portrait, {
    rest: 0,
    peak: 0,
    cell: 5,
    size: 7,
    budget: 2,
    fps: 24,
    figure: ".heroFigure",
    figureHover: 120,
  });
  tide.canvas?.addEventListener("webglcontextlost", () => portrait.classList.remove("glyphTideFigure"));
}

function initGallery(): void {
  const section = document.querySelector<HTMLElement>("#modules");
  const dialog = section?.querySelector<HTMLDialogElement>(".previewDialog");
  const viewport = dialog?.querySelector<HTMLElement>(".previewScroll");
  if (!section || !dialog || !viewport) return;

  for (const input of section.querySelectorAll<HTMLInputElement>('input[name="module"]')) {
    input.addEventListener("click", () => {
      if (section.getBoundingClientRect().top > window.innerHeight * 0.25) section.scrollIntoView();
    });
  }

  if (!dialog.showModal) return;
  for (const button of section.querySelectorAll<HTMLButtonElement>(".zoomShot")) {
    button.hidden = false;
    button.addEventListener("click", () => {
      const source = button.parentElement!;
      const zoomed = document.createElement("div");
      if (source.closest(".devicePair")) zoomed.className = source.className;
      for (const image of source.querySelectorAll("img")) zoomed.append(image.cloneNode());
      viewport.replaceChildren(zoomed);
      dialog.showModal();
      viewport.scrollTo(0, 0);
    });
  }
  dialog.addEventListener("click", event => {
    if (event.target === dialog || (event.target as Element).closest(".closeShot")) dialog.close();
  });
}

function initReveal(): void {
  if (reducedMotion()) return;
  for (const section of document.querySelectorAll("main > section[id]")) {
    onceVisible(section, () => section.classList.add("entered"), 0);
  }
}

// 复制按钮：成功后按钮文字短暂改成“已复制”，失败时提示手动复制，不吞掉错误。
function initCopy(): void {
  const feedback = copyFeedback[currentLocale];
  for (const button of document.querySelectorAll<HTMLButtonElement>("[data-copy]")) {
    const label = button.querySelector<HTMLElement>("[data-copy-label]");
    if (!label) continue;
    const idle = label.textContent;
    let timer: ReturnType<typeof setTimeout> | undefined;
    button.addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText(button.dataset.copy ?? "");
        label.textContent = feedback.ok;
      } catch {
        label.textContent = feedback.fail;
      }
      clearTimeout(timer);
      timer = setTimeout(() => { label.textContent = idle; }, copiedMs);
    });
  }
}

initLangSwitch();
initNavigation();
initGallery();
initReveal();
initCopy();
initDownloads();
initChat();
initCanvas();
initTide();
