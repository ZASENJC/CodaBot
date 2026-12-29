import path from "node:path";
import vue from "@vitejs/plugin-vue";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [vue()],
  css: { postcss: { plugins: [] } },
  build: {
    outDir: path.resolve(import.meta.dirname, "../../build/webCanvas/ui"),
    emptyOutDir: true,
  },
});
