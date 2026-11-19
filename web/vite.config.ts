import { fileURLToPath, URL } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

// In development the console runs on :5173 and forwards API calls to the API,
// so the browser talks to one origin, as it does in production where
// magentos-api serves web/dist itself.
const api = process.env.MAGENTOS_API_URL ?? "http://127.0.0.1:8080";
// The web shell's server, when VITE_MAGENTOS_SHELL=1 builds its screen in.
const shell = process.env.MAGENTOS_SHELL_URL ?? "http://127.0.0.1:8083";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  // Build flags (src/lib/build.ts) are always constants, even unset, so that
  // a screen built out is dropped from the bundle rather than hidden.
  define: {
    "import.meta.env.VITE_MAGENTOS_SHELL": JSON.stringify(process.env.VITE_MAGENTOS_SHELL ?? ""),
  },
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
      // Keeps the browser's Host, which the shell matches against its Origin.
      "/shell/ws": { target: shell, ws: true },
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
