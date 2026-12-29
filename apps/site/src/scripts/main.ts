import { initCanvas } from "./canvas";
import { initChat } from "./chat";
import { initDownloads } from "./downloads";
import { currentLocale, initLangSwitch } from "./locale";
import GlyphTide from "../vendor/glyphTide.js";

const copiedMs = 1600;

const copyFeedback = {
  zh: { ok: "已复制", fail: "请手动复制" },
  en: { ok: "Copied", fail: "Copy manually" },
} as const;

// 首屏字符潮汐。它从 logoMark.svg 采样字符轮廓，保留原 LOGO 设计并随指针产生波纹。
// 不支持 WebGL2、减弱动态效果或触屏设备时，SVG 仍作为无障碍与降级显示。
function initTide(): void {
  const hero = document.querySelector<HTMLElement>(".hero");
  if (!hero) return;
  const glyphSize = 6.5;
  GlyphTide.mount(hero, {
    rest: 0,
    windSpeed: 112,
    gustSize: 120,
    peak: 0.32,
    flick: 1,
    friction: 1,
    ripple: 1,
    cell: glyphSize,
    size: (glyphSize * 9) / 6.5,
    budget: 8,
    fps: 0,
    calm: ".heroCopy",
    figure: ".heroFigure",
    figureHover: 120,
  });
}

// 分区进入视口时轻轻上浮，减弱动效时直接显示，避免内容依赖脚本才能看到。
function initReveal(): void {
  const targets = document.querySelectorAll<HTMLElement>(".modeSection, #modules, #trust, #download, #faq, #community");
  if (!targets.length) return;
  const reduced = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  targets.forEach((target, index) => {
    target.classList.add("revealTarget");
    target.style.setProperty("--revealDelay", `${Math.min(index, 5) * 55}ms`);
  });
  if (reduced || !("IntersectionObserver" in window)) {
    targets.forEach(target => target.classList.add("isVisible"));
    return;
  }
  const observer = new IntersectionObserver(entries => {
    for (const entry of entries) {
      if (!entry.isIntersecting) continue;
      entry.target.classList.add("isVisible");
      observer.unobserve(entry.target);
    }
  }, { rootMargin: "0px 0px -12%" });
  targets.forEach(target => observer.observe(target));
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
initTide();
initReveal();
initCopy();
initDownloads();
initChat();
initCanvas();
