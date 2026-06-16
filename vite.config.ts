import path from "node:path";
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
  server: {
    host: "127.0.0.1",
    port: 1420,
    strictPort: true,
  },
  resolve: {
    alias: {
      "@app": path.resolve(__dirname, "./app"),
      "@core": path.resolve(__dirname, "./core"),
    },
  },
});
