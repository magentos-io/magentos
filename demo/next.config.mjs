import { fileURLToPath } from "node:url";

/**
 * Static export: the site and the console build are plain files, no server.
 * The repository root is the bundler's root so the site can reuse the console's
 * agent characters from ../web/src (their `@/` imports resolve through tsconfig).
 */
export default {
  output: "export",
  images: { unoptimized: true },
  trailingSlash: true,
  turbopack: { root: fileURLToPath(new URL("..", import.meta.url)) },
};
