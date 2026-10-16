import path from "node:path";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  server: {
    host: "127.0.0.1",
    port: 1420,
    strictPort: true,
    // Rust 编译产物和本地沙箱目录体积巨大，监听它们会拖慢甚至卡死开发服务器
    watch: {
      ignored: ["**/src-tauri/target/**", "**/.codex-home/**", "**/.codex-tmp/**"],
    },
  },
  optimizeDeps: {
    // 只从前端入口扫描依赖，避免默认的全目录 HTML 扫描进入 src-tauri/target
    entries: ["index.html"],
  },
  resolve: {
    alias: {
      "@app": path.resolve(__dirname, "./app"),
      "@core": path.resolve(__dirname, "./core"),
    },
  },
});
