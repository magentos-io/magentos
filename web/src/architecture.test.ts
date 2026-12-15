/**
 * The layout rules of web/README.md, checked on every `npm test`, so they
 * hold without anyone having to remember them.
 */
import { describe, expect, it } from "vitest";

// Every source file but the generated ones, as text.
const sources = import.meta.glob<string>(["/src/**/*.{ts,tsx}", "!/src/gen/**"], {
  query: "?raw",
  import: "default",
  eager: true,
});

/** Highest first: a folder may import its own group and any group below it. */
const LAYERS = [
  // The demo entry (docs: demo/README.md) sits beside main.tsx: it mounts the same app on fake data.
  ["main.tsx", "demo"],
  ["app"],
  ["features"],
  ["components"],
  ["workspace", "hooks"],
  ["api"],
  ["domain"],
  ["lib", "gen", "testing"],
];

const REACT = /^(react|react-dom)(\/|$)|^@tanstack\/|^radix-ui$/;

/** `api` for `/src/api/client.ts`, `main.tsx` for `/src/main.tsx`. */
const folderOf = (path: string) => path.replace(/^\/src\//, "").split("/")[0] ?? "";
const layerOf = (folder: string) => LAYERS.findIndex((group) => group.includes(folder));

function importsOf(source: string): string[] {
  const found: string[] = [];
  for (const match of source.matchAll(/(?:\bfrom\s*|\bimport\s*\(?\s*)["']([^"']+)["']/g)) {
    if (match[1]) found.push(match[1]);
  }
  return found;
}

function violations(): string[] {
  const found: string[] = [];
  for (const [path, source] of Object.entries(sources)) {
    const file = path.replace(/^\/src\//, "");
    const folder = folderOf(path);
    const isTest = file.endsWith(".test.ts");
    for (const spec of importsOf(source)) {
      if (spec.startsWith("../")) {
        found.push(`${file}: imports ${spec}; use @/ across folders`);
        continue;
      }
      if (!spec.startsWith("@/")) {
        if (
          !spec.startsWith(".") &&
          (folder === "domain" || folder === "lib") &&
          REACT.test(spec)
        ) {
          found.push(`${file}: imports ${spec}; ${folder}/ stays free of React`);
        }
        continue;
      }
      const target = spec.slice(2);
      const targetFolder = target.split("/")[0] ?? "";
      if (layerOf(targetFolder) === -1) {
        found.push(`${file}: imports ${spec}, a folder no layer names; add it to LAYERS`);
      } else if (layerOf(targetFolder) < layerOf(folder)) {
        found.push(`${file}: imports ${spec}, a layer above ${folder}/`);
      }
      if (targetFolder === "testing" && !isTest) {
        found.push(`${file}: imports ${spec}; only tests use testing/`);
      }
      if (folder === "features" && targetFolder === "features") {
        const screen = file.split("/")[1];
        if (target.split("/")[1] !== screen) {
          found.push(`${file}: imports ${spec}, another screen; move what both use to components/`);
        }
      }
    }
  }
  return found.sort();
}

describe("source layout", () => {
  it("reads the sources", () => {
    expect(Object.keys(sources).length).toBeGreaterThan(40);
    for (const path of Object.keys(sources)) {
      expect(layerOf(folderOf(path)), `${path} is in no layer`).not.toBe(-1);
    }
  });

  it("keeps every import pointing down the layers", () => {
    expect(violations()).toEqual([]);
  });
});
