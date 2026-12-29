import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";
import { i18nPlugin } from "@coda/i18n/vite";

export default defineConfig({
  root: fileURLToPath(new URL("./ui", import.meta.url)),
  plugins: [i18nPlugin(), vue()],
  server: {
    proxy: {
      "/api": { target: "http://127.0.0.1:" + (process.env.CODA_SERVER_PORT || 3000), changeOrigin: false },
    },
  },
  build: {
    outDir: fileURLToPath(new URL("../../../build/webWorkbench", import.meta.url)),
    emptyOutDir: true,
  },
});
