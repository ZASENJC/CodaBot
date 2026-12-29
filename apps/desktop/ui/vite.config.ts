import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import components from "unplugin-vue-components/vite";
import { appVersion } from "../../../appVersion";
import postcssConfig from "../../../postcss.config.ts";
import { i18nPlugin } from "@coda/i18n/vite";

const webRequire = createRequire(import.meta.url);
const vsmRequire = createRequire(webRequire.resolve("vue-stream-markdown/package.json"));
const katexCssPath = vsmRequire.resolve("katex/dist/katex.min.css");

const serverOrigin = `http://127.0.0.1:${process.env.CODA_SERVER_PORT || 3000}`;

export default defineConfig(({ mode }) => {
  if (mode === "web") throw new Error("浏览器接力请使用 dev:relayUi 或 build:relayUi");
  // 桌面正式构建按需加载已安装的签名模块，独立 App 只内嵌自身前端。
  const rawProduct = process.env.CODA_APP_PRODUCT?.trim();
  const appProduct = rawProduct === "work" || rawProduct === "harness" || rawProduct === "science" ? rawProduct
    : "bot";
  const workbenchMode = process.env.CODA_WEB_WORKBENCH === "installed" ? "installed"
    : process.env.CODA_WEB_WORKBENCH === "disabled" ? "disabled"
    : process.env.CODA_WEB_WORKBENCH === "bundled" ? "bundled"
    : appProduct === "harness" || appProduct === "science" ? "disabled"
    : "bundled";
  const harnessMode = process.env.CODA_WEB_HARNESS === "disabled" ? "disabled"
    : process.env.CODA_WEB_HARNESS === "installed" ? "installed"
    : process.env.CODA_WEB_HARNESS === "bundled" ? "bundled"
    : appProduct === "work" || appProduct === "science" ? "disabled"
    : "bundled";
  const scienceMode = process.env.CODA_WEB_SCIENCE === "disabled" ? "disabled"
    : process.env.CODA_WEB_SCIENCE === "installed" ? "installed"
    : process.env.CODA_WEB_SCIENCE === "bundled" ? "bundled"
    : appProduct === "work" || appProduct === "harness" ? "disabled"
    : "bundled";
  const newsMode = appProduct !== "bot"
    ? "disabled"
    : process.env.CODA_WEB_NEWS === "disabled" ? "disabled" : "bundled";
  const installedWorkbench = workbenchMode === "installed";
  const disabledWorkbench = workbenchMode === "disabled";
  const installedHarness = harnessMode === "installed";
  const disabledHarness = harnessMode === "disabled";
  const installedScience = scienceMode === "installed";
  const disabledScience = scienceMode === "disabled";
  const disabledNews = newsMode === "disabled";
  return {
    css: { postcss: postcssConfig },
    define: {
      "import.meta.env.appVersion": JSON.stringify(appVersion),
      "import.meta.env.VITE_CODA_PRODUCT": JSON.stringify(appProduct),
      "import.meta.env.VITE_CODA_RELAY_WEB_ORIGIN": JSON.stringify(
        new URL(process.env.CODA_DESKTOP_WORKBENCH_ORIGIN?.trim() || "https://web.codabot.app").origin,
      ),
      "import.meta.env.VITE_CODA_WORKBENCH": JSON.stringify(workbenchMode),
      "import.meta.env.VITE_CODA_HARNESS": JSON.stringify(harnessMode),
      "import.meta.env.VITE_CODA_SCIENCE": JSON.stringify(scienceMode),
      "import.meta.env.VITE_CODA_NEWS": JSON.stringify(newsMode),
    },
    server: {
      // 独立前端可代理指定后台，嵌入式开发请求始终由 Rust 网关接收。
      proxy: mode !== "desktop" ? {
        "/mcp": { target: serverOrigin, changeOrigin: false },
        "/a2a": { target: serverOrigin, changeOrigin: false },
        "/api": {
          target: serverOrigin,
          changeOrigin: false,
          configure(proxy) {
            proxy.on("proxyReq", (request, incoming) => {
              request.setHeader("x-coda-local-client", ["127.0.0.1", "::1", "::ffff:127.0.0.1"].includes(incoming.socket.remoteAddress ?? "") ? "1" : "0");
            });
          },
        },
      } : undefined,
    },
    optimizeDeps: {
      // 预打包 @coda/doc-editors 等按需动态模块依赖，避免开发态首次打开文档时触发二次优化导致 vue 实例分叉。
      include: ["vue", "@tabler/icons-vue"],
    },
    resolve: {
      dedupe: ["vue", "@vue/runtime-core", "@vue/runtime-dom", "@vue/shared", "element-plus", "axios", "@form-create/element-ui"],
      alias: [
        ...(disabledWorkbench
          ? [{ find: /^@\/lib\/workbenchSource$/, replacement: fileURLToPath(new URL("./src/lib/workbenchUnavailable.ts", import.meta.url)) }]
          : installedWorkbench
          ? [{ find: /^@\/lib\/workbenchSource$/, replacement: fileURLToPath(new URL("./src/lib/workbenchInstalled.ts", import.meta.url)) }]
          : []),
        ...(disabledHarness
          ? [{ find: /^@\/lib\/harnessSource$/, replacement: fileURLToPath(new URL("./src/lib/harnessUnavailable.ts", import.meta.url)) }]
          : installedHarness
          ? [{ find: /^@\/lib\/harnessSource$/, replacement: fileURLToPath(new URL("./src/lib/harnessInstalled.ts", import.meta.url)) }]
          : []),
        ...(disabledScience
          ? [{ find: /^@\/lib\/scienceSource$/, replacement: fileURLToPath(new URL("./src/lib/scienceUnavailable.ts", import.meta.url)) }]
          : installedScience
          ? [{ find: /^@\/lib\/scienceSource$/, replacement: fileURLToPath(new URL("./src/lib/scienceInstalled.ts", import.meta.url)) }]
          : []),
        ...(disabledNews
          ? [{ find: /^@\/lib\/newsSource$/, replacement: fileURLToPath(new URL("./src/lib/newsUnavailable.ts", import.meta.url)) }]
          : []),
        { find: "@", replacement: fileURLToPath(new URL("./src", import.meta.url)) },
        { find: /^shiki$/, replacement: fileURLToPath(new URL("./src/lib/shiki.ts", import.meta.url)) },
        { find: /^katex\/dist\/katex\.min\.css$/, replacement: katexCssPath },
      ],
    },
    build: {
      outDir: "../../../build/web",
      emptyOutDir: true,
      // 设备屏幕页只在 Coda Bot 桌面端由外壳打开。
      rollupOptions: {
        input: appProduct !== "bot"
          ? ["index.html"]
          : ["index.html", "deviceScreen.html"],
      },
    },
    plugins: [
      i18nPlugin(),
      vue(),
      components({
        globsExclude: ["src/components/settings/panels/**/*Dialog.vue"],
        // 省略模块包时少用几个组件，不改写声明文件，避免每次构建都弄脏工作树。
        dts: installedWorkbench || disabledWorkbench || installedHarness || disabledHarness || installedScience || disabledScience || disabledNews ? false : "src/types/components.d.ts",
        resolvers: [
          (name) => {
            if (name.startsWith("Icon")) return { name, from: "@tabler/icons-vue" };
          },
        ],
      }),
    ],
  };
});
