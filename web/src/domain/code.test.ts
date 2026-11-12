import { describe, expect, it } from "vitest";
import {
  branchName,
  crumbs,
  fileLines,
  formatSize,
  isCommitSha,
  isWebUrl,
  joinPath,
  parentPath,
  remoteKey,
  remoteOf,
} from "./code";

describe("paths", () => {
  it("lists every directory above a path, then the path", () => {
    expect(crumbs("src/api/mod.rs")).toEqual([
      { name: "src", path: "src" },
      { name: "api", path: "src/api" },
      { name: "mod.rs", path: "src/api/mod.rs" },
    ]);
    expect(crumbs("")).toEqual([]);
  });

  it("finds the directory that holds a path", () => {
    expect(parentPath("src/api/mod.rs")).toBe("src/api");
    expect(parentPath("README.md")).toBe("");
    expect(parentPath("")).toBe("");
  });

  it("joins a name to a directory, the root included", () => {
    expect(joinPath("src", "lib.rs")).toBe("src/lib.rs");
    expect(joinPath("", "README.md")).toBe("README.md");
  });
});

describe("formatSize", () => {
  it("uses the largest unit that keeps the number small", () => {
    expect(formatSize(0)).toBe("0 B");
    expect(formatSize(1023)).toBe("1023 B");
    expect(formatSize(1024)).toBe("1.0 KB");
    expect(formatSize(1536)).toBe("1.5 KB");
    expect(formatSize(20 * 1024)).toBe("20 KB");
    expect(formatSize(3.4 * 1024 * 1024)).toBe("3.4 MB");
  });
});

describe("isCommitSha", () => {
  it("accepts a full SHA-1 or SHA-256 in either case and nothing shorter", () => {
    expect(isCommitSha("a".repeat(40))).toBe(true);
    expect(isCommitSha("A".repeat(64))).toBe(true);
    expect(isCommitSha("a".repeat(39))).toBe(false);
    expect(isCommitSha("main")).toBe(false);
    expect(isCommitSha("g".repeat(40))).toBe(false);
    expect(isCommitSha(undefined)).toBe(false);
  });
});

describe("fileLines", () => {
  it("does not count the line break that ends the last line", () => {
    expect(fileLines("a\nb\n")).toEqual(["a", "b"]);
    expect(fileLines("a\nb")).toEqual(["a", "b"]);
    expect(fileLines("a\r\nb\r\n")).toEqual(["a", "b"]);
  });

  it("keeps blank lines, and an empty file has no lines", () => {
    expect(fileLines("a\n\nb")).toEqual(["a", "", "b"]);
    expect(fileLines("\n")).toEqual([""]);
    expect(fileLines("")).toEqual([]);
  });
});

describe("remotes", () => {
  it("compares remotes without their case, slash, or .git", () => {
    expect(remoteKey("https://github.com/Acme/App.git/")).toBe(
      remoteKey("https://github.com/acme/app"),
    );
    expect(remoteKey("https://github.com/acme/app")).not.toBe(
      remoteKey("https://github.com/acme/other"),
    );
  });

  it("builds the clone URL from the page the host listed", () => {
    expect(remoteOf("https://github.com/acme/app")).toBe("https://github.com/acme/app.git");
    expect(remoteOf("https://github.com/acme/app/")).toBe("https://github.com/acme/app.git");
    expect(remoteOf("https://github.com/acme/app.git")).toBe("https://github.com/acme/app.git");
    expect(remoteOf(null)).toBeNull();
  });

  it("names a branch without its refs/heads prefix", () => {
    expect(branchName("refs/heads/main")).toBe("main");
    expect(branchName("release/1.0")).toBe("release/1.0");
  });
});

describe("isWebUrl", () => {
  it("follows web addresses only", () => {
    expect(isWebUrl("https://github.com/login/oauth/authorize?client_id=x")).toBe(true);
    expect(isWebUrl("http://127.0.0.1:8080/x")).toBe(true);
    expect(isWebUrl("javascript:alert(1)")).toBe(false);
    expect(isWebUrl("data:text/html,x")).toBe(false);
    expect(isWebUrl("not a url")).toBe(false);
  });
});
