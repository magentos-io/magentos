import { fileURLToPath, URL } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

// In development the console runs on :5173 and forwards API calls to the API,
// so the browser talks to one origin, as it does in production where
// magentos-api serves web/dist itself.
const api = process.env.MAGENTOS_API_URL ?? "http://127.0.0.1:8080";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) },
  },
  server: {
    port: 5173,
    strictPort: true,
    proxy: {
      "/v1": { target: api, changeOrigin: true },
      "/healthz": { target: api, changeOrigin: true },
      "/readyz": { target: api, changeOrigin: true },
    },
  },
  build: {
    // magentos-api embeds this folder with its `console` feature.
    outDir: "dist",
    emptyOutDir: true,
    sourcemap: false,
    // The ELK layout worker is one prebuilt 1.4 MB script, loaded only by the graph.
    chunkSizeWarningLimit: 1500,
  },
  test: {
    environment: "node",
    include: ["src/**/*.test.ts"],
  },
});
