<template>
  <span v-show="on" ref="root" class="glowField composerLight" :class="{ live, listening, paused }" aria-hidden="true">
    <span v-for="side in ['inside', 'reflection']" :key="side" class="lightWindow" :class="side">
      <span class="lightLevel">
        <span v-for="band in bands" :key="band.name" class="lightBand" :class="band.name" :style="band.style">
          <span class="spectrum" />
        </span>
      </span>
    </span>
  </span>
</template>

<script lang="ts">
// 对齐原生 ComposerLight.shape。只在首次使用时生成三张透明度蒙版，所有输入框与倒影共用。
function arcMask(height: number, softness: number) {
  const canvas = document.createElement("canvas");
  const width = canvas.width = 320;
  const rows = canvas.height = 96;
  const context = canvas.getContext("2d");
  if (!context) return "radial-gradient(ellipse 48% 50% at 50% 100%, black, transparent)";
  const pixels = context.createImageData(width, rows);
  for (let i = 0; i < width; i++) {
    const x = 2 * i / (width - 1) - 1;
    const curve = height * Math.exp(-6 * x * x);
    const horizontal = Math.exp(-4.2 * x * x);
    const spread = softness * (1 - 0.55 * Math.abs(x));
    for (let j = 0; j < rows; j++) {
      const d = (1 - j / (rows - 1) - curve) / spread;
      pixels.data[(j * width + i) * 4 + 3] = 255 * horizontal * Math.exp(-d * d);
    }
  }
  context.putImageData(pixels, 0, 0);
  return `url("${canvas.toDataURL()}")`;
}

function createBands() {
  return [
    { name: "mist", height: 0.08, softness: 0.47, shift: 0, hue: 12.4, wave: 9.4, breath: 2.7, drift: [48, -38, 12] },
    { name: "ribbon", height: 0.2, softness: 0.16, shift: 1, hue: 16.5, wave: 10.1, breath: 2.1, drift: [27, -30, 3] },
    { name: "rim", height: 0.015, softness: 0.087, shift: 3, hue: 11.2, wave: 8.9, breath: 2.5, drift: [-50, 35, -12] },
  ].map(band => ({
    name: band.name,
    style: {
      maskImage: arcMask(band.height, band.softness),
      "--hue": `${band.hue}s`,
      "--phase": `${-band.shift * band.hue / 7}s`,
      "--wave": `${band.wave}s`,
      "--breath": `${band.breath}s`,
      "--first": `${band.drift[0]}px`,
      "--second": `${band.drift[1]}px`,
      "--third": `${band.drift[2]}px`,
    },
  }));
}

let sharedBands: ReturnType<typeof createBands> | undefined;
</script>

<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from "vue";

withDefaults(defineProps<{ on?: boolean; live: boolean; listening?: boolean }>(), { on: true });
const bands = (sharedBands ??= createBands());
const root = ref<HTMLElement>();
const paused = ref(false);
let observer: IntersectionObserver | undefined;
let visible = true;

function syncPlayback() {
  paused.value = !visible || document.hidden;
}

onMounted(() => {
  observer = new IntersectionObserver(entries => {
    visible = entries[entries.length - 1].isIntersecting;
    syncPlayback();
  });
  observer.observe(root.value!);
  document.addEventListener("visibilitychange", syncPlayback);
  syncPlayback();
});

onBeforeUnmount(() => {
  observer?.disconnect();
  document.removeEventListener("visibilitychange", syncPlayback);
});
</script>

<style scoped lang="scss">
.composerLight {
  --strength: 0.87;
  --brightness: 0.85;
  --duration: 280ms;
  position: absolute;
  inset: 0;
  z-index: -1;
  border-radius: inherit;
  pointer-events: none;

  &.live, :focus-within > & {
    --strength: 1.08;
    --brightness: 1;
  }

  &.listening {
    --strength: calc(0.65 + 0.52 * var(--voiceLevel, 0));
    --brightness: calc(0.82 + 0.18 * var(--voiceLevel, 0));
    --duration: 100ms;
  }

  &::after {
    content: "";
    position: absolute;
    inset: 0;
    border: 0.7px solid var(--uiTextPrimary);
    border-radius: inherit;
    opacity: 0.09;
    mask-image: linear-gradient(black, rgb(0 0 0 / 55%) 45%, transparent 95%);
  }

  .lightWindow {
    position: absolute;
    inset: 0;
    overflow: hidden;

    &.inside {
      border-radius: inherit;
      // 亮峰留在文字下方。即使多行聚焦或暂停在最亮的一帧，也只让淡雾进入文字区。
      mask-image: linear-gradient(to top, rgb(0 0 0 / 40%), rgb(0 0 0 / 62%) 6px,
        rgb(0 0 0 / 76%) 9px, rgb(0 0 0 / 16%) 14px, rgb(0 0 0 / 10%) 20px, transparent 80px);
    }

    // 翻转轴埋入底板 8px，只露出光峰之后逐渐淡去的部分。
    &.reflection {
      top: 100%;
      bottom: auto;
      height: 34px;
      opacity: 0.4;
      mask-image: linear-gradient(to right, transparent 7%, black 34% 66%, transparent 93%);

      .lightLevel {
        bottom: calc(100% + 8px);
        transform: scaleY(calc(-1 * var(--strength)));
      }
    }

    .lightLevel {
      position: absolute;
      inset: auto 0 0;
      height: min(100%, 132px);
      transform-origin: 50% 100%;
      transform: scaleY(var(--strength));
      opacity: var(--brightness);
      transition: transform var(--duration) ease, opacity var(--duration) ease;

      .lightBand {
        position: absolute;
        inset: auto -21% 0;
        height: min(100%, 48px);
        overflow: hidden;
        mask-size: 100% 100%;
        animation: lightDrift var(--wave) ease-in-out infinite, lightBreath var(--breath) linear alternate infinite;
        animation-play-state: var(--playback, running);

        &.mist {
          --peak: var(--uiGlowMist);
          height: 100%;
        }
        &.ribbon {
          --peak: var(--uiGlowRibbon);
          &::after {
            content: "";
            position: absolute;
            inset: 0;
            background: var(--uiGlowRibbonTint);
          }
        }
        &.rim { --peak: var(--uiGlowRim); }

        // 原生色带横跨 8 个色格，7 格循环一次。在双倍宽的色层里平移 7/16，避免逐帧重绘渐变。
        .spectrum {
          position: absolute;
          inset: 0 -100% 0 0;
          background: linear-gradient(to right, var(--uiGlowSpectrum)) 0 0 / 43.75% 100% repeat-x;
          animation: lightHue var(--hue) linear var(--phase) infinite;
          animation-play-state: var(--playback, running);
        }
      }
    }
  }

  &.paused { --playback: paused; }

  @media (prefers-reduced-motion: reduce) {
    --duration: 0ms;
    --playback: paused;
    &.listening { --voiceLevel: 0; --duration: 0ms; }
  }

  @media (prefers-reduced-transparency: reduce), (forced-colors: active) {
    display: none;
  }
}

@keyframes lightHue {
  to { transform: translateX(-43.75%); }
}

@keyframes lightDrift {
  0%, 100% { transform: translateX(0); }
  25% { transform: translateX(var(--first)); }
  50% { transform: translateX(var(--second)); }
  75% { transform: translateX(var(--third)); }
}

@keyframes lightBreath {
  from { opacity: var(--peak); }
  to { opacity: calc(var(--peak) * 0.58); }
}
</style>
