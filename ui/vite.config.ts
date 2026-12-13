import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

const backendTarget = process.env.DMA_API_TARGET || "http://127.0.0.1:18787";

export default defineConfig({
  plugins: [react()],
  server: {
    port: 5173,
    proxy: {
      "/api": {
        target: backendTarget,
        changeOrigin: true,
      },
    },
  },
  build: {
    outDir: "dist",
    emptyOutDir: true,
    sourcemap: false,
  },
});
