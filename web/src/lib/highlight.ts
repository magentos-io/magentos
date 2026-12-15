/**
 * A small syntax highlighter for the console's editors: JSON, YAML, and the
 * Markdown of a skill (with its YAML front matter). It colours text as it is
 * typed and never decides whether a document is valid; the API does.
 */

export type Language = "json" | "yaml" | "markdown";

export type TokenKind =
  | "plain"
  | "key"
  | "string"
  | "number"
  | "literal"
  | "comment"
  | "punctuation"
  | "heading"
  | "code"
  | "marker";

export type Token = { text: string; kind: TokenKind };

type Rule = readonly [RegExp, TokenKind];

const JSON_RULES: readonly Rule[] = [
  [/^"(?:[^"\\]|\\.)*"(?=\s*:)/, "key"],
  [/^"(?:[^"\\]|\\.)*"?/, "string"],
  [/^-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/, "number"],
  [/^(?:true|false|null)\b/, "literal"],
  [/^[{}[\],:]/, "punctuation"],
];

const YAML_VALUE_RULES: readonly Rule[] = [
  [/^#.*/, "comment"],
  [/^"(?:[^"\\]|\\.)*"?/, "string"],
  [/^'(?:[^']|'')*'?/, "string"],
  [/^-?\d+(?:\.\d+)?(?=\s|$|,|\])/, "number"],
  [/^(?:true|false|null|yes|no|~)(?=\s|$|,|\])/, "literal"],
  [/^[[\]{},|>&*!-](?=\s|$|[[\]{},])/, "punctuation"],
];

/** Splits `line` by the first matching rule at each position. */
function scan(line: string, rules: readonly Rule[]): Token[] {
  const tokens: Token[] = [];
  let plain = "";
  const flush = () => {
    if (plain) tokens.push({ text: plain, kind: "plain" });
    plain = "";
  };
  let rest = line;
  while (rest.length > 0) {
    const hit = rules
      .map(([pattern, kind]) => [pattern.exec(rest), kind] as const)
      .find(([m]) => m);
    if (hit?.[0] && hit[0][0].length > 0) {
      flush();
      tokens.push({ text: hit[0][0], kind: hit[1] });
      rest = rest.slice(hit[0][0].length);
    } else {
      plain += rest[0];
      rest = rest.slice(1);
    }
  }
  flush();
  return tokens;
}

function yamlLine(line: string): Token[] {
  const key = /^(\s*(?:-\s+)?)([^\s#:"'[\]{},][^#:]*?)(\s*:)(?=\s|$)(.*)$/.exec(line);
  if (key) {
    return [
      { text: key[1] ?? "", kind: "plain" },
      { text: key[2] ?? "", kind: "key" },
      { text: key[3] ?? "", kind: "punctuation" },
      ...scan(key[4] ?? "", YAML_VALUE_RULES),
    ];
  }
  const indent = /^\s*/.exec(line)?.[0] ?? "";
  return [{ text: indent, kind: "plain" }, ...scan(line.slice(indent.length), YAML_VALUE_RULES)];
}

function markdownLine(line: string): Token[] {
  if (/^\s{0,3}#{1,6}\s/.test(line)) return [{ text: line, kind: "heading" }];
  const bullet = /^(\s*(?:[-*+]|\d+\.)\s+)(.*)$/.exec(line);
  const body = (bullet ? bullet[2] : line) ?? "";
  const inline: Token[] = [];
  for (const part of body.split(/(`[^`]*`|\*\*[^*]+\*\*)/)) {
    if (!part) continue;
    inline.push({
      text: part,
      kind: part.startsWith("`") ? "code" : part.startsWith("**") ? "marker" : "plain",
    });
  }
  return bullet ? [{ text: bullet[1] ?? "", kind: "punctuation" }, ...inline] : inline;
}

/** The tokens of each line of `text`; joining a line's tokens gives the line back. */
export function highlight(text: string, language: Language): Token[][] {
  const lines = text.split("\n");
  if (language === "json") return lines.map((line) => scan(line, JSON_RULES));
  if (language === "yaml") return lines.map(yamlLine);
  let front = lines[0]?.trim() === "---";
  let fenced = false;
  return lines.map((line, index) => {
    if (front) {
      if (index > 0 && line.trim() === "---") {
        front = false;
        return [{ text: line, kind: "marker" as const }];
      }
      return index === 0 ? [{ text: line, kind: "marker" as const }] : yamlLine(line);
    }
    if (/^\s*```/.test(line)) {
      fenced = !fenced;
      return [{ text: line, kind: "marker" as const }];
    }
    return fenced ? [{ text: line, kind: "code" as const }] : markdownLine(line);
  });
}

/** The language of a file name, by its extension. */
export function languageOf(name: string): Language {
  const lower = name.toLowerCase();
  if (lower.endsWith(".json")) return "json";
  if (lower.endsWith(".yaml") || lower.endsWith(".yml")) return "yaml";
  return "markdown";
}

/** Guesses whether pasted guardrail text is JSON or YAML. */
export function sniff(text: string): Language {
  const start = text.trimStart()[0];
  return start === "{" || start === "[" ? "json" : "yaml";
}
