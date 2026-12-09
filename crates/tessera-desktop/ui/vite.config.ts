import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

/**
 * 界面只跑在 Electron 里：后端命令走 `src/platform/*` 桥接，
 * 主进程负责转发给 tessera-daemon；只有一种目标，不需要别名。
 */
export default defineConfig({
  plugins: [react()],
  // Electron 生产环境用 file:// 加载 dist，资源必须走相对路径。
  base: "./",
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
  },
  build: {
    target: "chrome110",
    outDir: "dist",
    emptyOutDir: true,
  },
});
