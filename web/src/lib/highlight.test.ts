import { describe, expect, it } from "vitest";
import { highlight, languageOf, sniff } from "./highlight";

const kinds = (text: string, language: Parameters<typeof highlight>[1]) =>
  highlight(text, language).map((line) => line.map((token) => [token.text, token.kind]));

describe("highlight", () => {
  it("gives every line back when its tokens are joined", () => {
    const text = '{\n  "a": [1, true, "x"],\n  "b": null\n}';
    for (const language of ["json", "yaml", "markdown"] as const) {
      const lines = highlight(text, language).map((line) => line.map((t) => t.text).join(""));
      expect(lines.join("\n")).toBe(text);
    }
  });

  it("tells JSON keys from values", () => {
    expect(kinds('"a": 1', "json")[0]).toEqual([
      ['"a"', "key"],
      [":", "punctuation"],
      [" ", "plain"],
      ["1", "number"],
    ]);
  });

  it("reads the front matter of a skill as YAML and the rest as Markdown", () => {
    const lines = kinds("---\nname: review\n---\n# Title\nuse `x`", "markdown");
    expect(lines[0]).toEqual([["---", "marker"]]);
    expect(lines[1]?.[1]).toEqual(["name", "key"]);
    expect(lines[3]).toEqual([["# Title", "heading"]]);
    expect(lines[4]?.[1]).toEqual(["`x`", "code"]);
  });

  it("does not read a fenced block as Markdown", () => {
    expect(kinds("```\n# not a heading\n```", "markdown")[1]).toEqual([
      ["# not a heading", "code"],
    ]);
  });

  it("colours YAML comments, keys and list items", () => {
    expect(kinds("- name: a # why", "yaml")[0]?.[1]).toEqual(["name", "key"]);
    expect(kinds("# only", "yaml")[0]).toEqual([
      ["", "plain"],
      ["# only", "comment"],
    ]);
  });
});

describe("languageOf and sniff", () => {
  it("chooses by extension and by first character", () => {
    expect(languageOf("rules.YML")).toBe("yaml");
    expect(languageOf("SKILL.md")).toBe("markdown");
    expect(sniff('  {"guardrails": []}')).toBe("json");
    expect(sniff("guardrails: []")).toBe("yaml");
  });
});
