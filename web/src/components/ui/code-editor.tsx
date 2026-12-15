import { useRef } from "react";
import { highlight, type Language, type TokenKind } from "@/lib/highlight";
import { cn } from "@/lib/utils";

const COLORS: Record<TokenKind, string> = {
  plain: "",
  key: "text-sky-700 dark:text-sky-300",
  string: "text-emerald-700 dark:text-emerald-300",
  number: "text-amber-700 dark:text-amber-300",
  literal: "text-violet-700 dark:text-violet-300",
  comment: "italic text-muted-foreground",
  punctuation: "text-muted-foreground",
  heading: "font-semibold text-sky-800 dark:text-sky-200",
  code: "text-rose-700 dark:text-rose-300",
  marker: "text-violet-700 dark:text-violet-300",
};

const LAYER = "m-0 whitespace-pre-wrap break-words p-2 font-mono text-xs leading-[18px]";

/**
 * An editor with syntax highlighting: a transparent textarea over a coloured
 * copy of its text, so typing, selection, undo and accessibility stay the
 * browser's own. Tab is left alone, so the keyboard can always leave it.
 */
export function CodeEditor({
  value,
  onChange,
  language,
  label,
  className,
  placeholder,
  readOnly = false,
  marks,
}: {
  value: string;
  onChange: (value: string) => void;
  language: Language;
  label: string;
  className?: string;
  placeholder?: string;
  readOnly?: boolean;
  /** Lines to shade, by line number from 1: a warning or a block. */
  marks?: Readonly<Record<number, "warn" | "block">>;
}) {
  const colored = useRef<HTMLPreElement>(null);
  const lines = highlight(value, language);
  return (
    <div
      className={cn(
        "relative min-h-48 overflow-hidden rounded-lg border border-border-strong bg-surface",
        className,
      )}
    >
      <pre
        ref={colored}
        aria-hidden
        className={cn(LAYER, "pointer-events-none absolute inset-0 overflow-hidden")}
      >
        {lines.map((line, index) => (
          <div
            // biome-ignore lint/suspicious/noArrayIndexKey: a line's identity is its position.
            key={index}
            data-line={index}
            data-mark={marks?.[index + 1]}
            className={cn(
              "-mx-2 px-2",
              marks?.[index + 1] === "block" && "bg-destructive/15",
              marks?.[index + 1] === "warn" && "bg-status-validating/15",
            )}
          >
            {line.length === 0 || (line.length === 1 && line[0]?.text === "")
              ? "​"
              : line.map((token, at) => (
                  // biome-ignore lint/suspicious/noArrayIndexKey: a token's identity is its position.
                  <span key={at} className={COLORS[token.kind]}>
                    {token.text}
                  </span>
                ))}
          </div>
        ))}
        {"\n"}
      </pre>
      <textarea
        aria-label={label}
        spellCheck={false}
        readOnly={readOnly}
        placeholder={placeholder}
        value={value}
        onChange={(event) => onChange(event.target.value)}
        onScroll={(event) => {
          if (colored.current) {
            colored.current.scrollTop = event.currentTarget.scrollTop;
            colored.current.scrollLeft = event.currentTarget.scrollLeft;
          }
        }}
        className={cn(
          LAYER,
          "relative block h-full min-h-48 w-full resize-y border-0 bg-transparent text-transparent caret-foreground outline-none selection:bg-primary/20 placeholder:text-faint",
        )}
      />
    </div>
  );
}
