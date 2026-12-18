import { fileURLToPath, URL } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

// In development the console runs on :5173 and forwards API calls to the API,
// so the browser talks to one origin, as it does in production where
// magentos-api serves web/dist itself.
const api = process.env.MAGENTOS_API_URL ?? "http://127.0.0.1:8080";
// The web shell, a service of its own (docs/SHELL.md).
const shell = process.env.MAGENTOS_SHELL_URL ?? "http://127.0.0.1:8083";

export default defineConfig(({ mode }) => ({
  // The demo build (`vite build --mode demo`) runs on fake data inside demo/.
  base: mode === "demo" ? "/console/" : "/",
  plugins: [react(), tailwindcss()],
  // Names this build, so the cache kept in the browser starts afresh after a deploy.
  define: { __BUILD_ID__: JSON.stringify(Date.now().toString(36)) },
  resolve: {
    alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) },
  },
  server: {
    port: 5173,
    strictPort: true,
    proxy: {
      "/v1": { target: api, changeOrigin: true },
      "/identity": { target: api, changeOrigin: true },
      "/analytics": { target: api, changeOrigin: true },
      "/healthz": { target: api, changeOrigin: true },
      "/readyz": { target: api, changeOrigin: true },
      // Keeps the browser's Host, which the shell matches against its Origin.
      "/shell/ws": { target: shell, ws: true },
    },
  },
  build: {
    // magentos-api embeds this folder with its `console` feature.
    outDir: mode === "demo" ? "../demo/public/console" : "dist",
    emptyOutDir: true,
    rollupOptions: mode === "demo" ? { input: "demo.html" } : undefined,
    sourcemap: false,
    // The ELK layout worker is one prebuilt 1.4 MB script, loaded only by the graph.
    chunkSizeWarningLimit: 1500,
  },
  test: {
    environment: "node",
    include: ["src/**/*.test.{ts,tsx}"],
    // Screen tests (`*.test.tsx`) opt into a DOM with `// @vitest-environment jsdom`.
  },
}));
