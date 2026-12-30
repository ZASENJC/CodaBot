import { execFileSync } from "node:child_process";
import path from "node:path";
import vue from "@vitejs/plugin-vue";
import { defineConfig } from "vite";

const output = path.resolve(import.meta.dirname, "../../build/webCanvas");

export default defineConfig({
  plugins: [
    vue(),
    {
      name: "webCanvasServer",
      apply: "build",
      writeBundle() {
        // Vite 设置的生产模式仅用于页面，服务端须在容器启动时读取运行环境。
        const env = { ...process.env };
        delete env.NODE_ENV;
        // Windows 下跨目录创建相对输出路径可能失败，应与前端使用同一个绝对构建根目录。
        execFileSync("bun", ["build", "server/index.ts", "--target=bun", "--outdir", path.join(output, "server")], {
          cwd: import.meta.dirname,
          env,
          stdio: "inherit",
        });
      },
    },
  ],
  css: { postcss: { plugins: [] } },
  build: {
    outDir: path.join(output, "ui"),
    emptyOutDir: true,
  },
});
