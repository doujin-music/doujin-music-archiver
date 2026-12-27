import { defineConfig, loadEnv } from "vite";
import react from "@vitejs/plugin-react";

const backendTarget = process.env.DMA_API_TARGET || "http://127.0.0.1:18787";

export default defineConfig(({ mode }) => {
  const { VITE_CATALOG_API_BASE: base } = loadEnv(mode, process.cwd(), "VITE_");
  if (base !== undefined) {
    const message = "VITE_CATALOG_API_BASE 需要不含路径和凭据的 HTTPS 根地址";
    if (!URL.canParse(base)) throw new Error(message);
    const url = new URL(base);
    if (url.protocol !== "https:" || base.replace(/\/$/, "") !== url.origin) {
      throw new Error(message);
    }
  }

  return {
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
  };
});
