"use client";

import { useEffect, useState } from "react";

export type View = "idle" | "typing" | "checks" | "diff" | "refused" | "merged";

const FILE = "src/cart.rs";

const BEFORE = [
  "impl Cart {",
  "    pub fn total(&self) -> Money {",
  "        self.lines.iter().map(|l| l.price).sum()",
  "    }",
  "}",
];

const AFTER = [
  "impl Cart {",
  "    pub fn total(&self) -> Money {",
  "        self.lines",
  "            .iter()",
  "            .map(|line| line.price * line.quantity)",
  "            .sum::<Money>()",
  "            .apply(&self.discount)",
  "    }",
  "",
  "    /// Lines whose stock ran out since they were added.",
  "    pub fn unavailable(&self, stock: &Stock) -> Vec<&Line> {",
  "        self.lines.iter().filter(|l| !stock.has(l.sku, l.quantity)).collect()",
  "    }",
  "}",
];

const TYPED = AFTER.join("\n");

const CHECKS = ["cargo fmt", "cargo clippy", "cargo test · 148 passed"];

/** Words and symbols get a colour, so the typing reads as code. */
function highlight(line: string) {
  const parts = line.split(/(\b(?:impl|pub|fn|self|let|Vec|Money)\b|\/\/\/.*$|&|::<?\w*>?)/g);
  return parts.map((part, i) => {
    const key = `${i}-${part}`;
    if (part.startsWith("///")) return <span key={key} className="c-com">{part}</span>;
    if (/^(impl|pub|fn|self|let)$/.test(part)) return <span key={key} className="c-kw">{part}</span>;
    if (/^(Vec|Money)$/.test(part)) return <span key={key} className="c-ty">{part}</span>;
    return part;
  });
}

function Window({ title, children, badge }: { title: string; children: React.ReactNode; badge?: React.ReactNode }) {
  return (
    <div className="editor">
      <div className="editor-bar">
        <i />
        <i />
        <i />
        <span>{title}</span>
        {badge}
      </div>
      {children}
    </div>
  );
}

export function CodePanel({
  view,
  agent,
  onApprove,
}: {
  view: View;
  agent: string;
  onApprove: () => void;
}) {
  const [chars, setChars] = useState(0);
  const [checked, setChecked] = useState(0);

  useEffect(() => {
    if (view !== "typing") {
      setChars(view === "idle" ? 0 : TYPED.length);
      return;
    }
    setChars(0);
    const id = setInterval(() => setChars((value) => Math.min(TYPED.length, value + 3)), 40);
    return () => clearInterval(id);
  }, [view]);

  useEffect(() => {
    if (view !== "checks") {
      setChecked(0);
      return;
    }
    const id = setInterval(() => setChecked((value) => Math.min(CHECKS.length, value + 1)), 650);
    return () => clearInterval(id);
  }, [view]);

  if (view === "idle") {
    return (
      <Window title="Waiting for a lease">
        <pre className="code idle">
          <span className="c-com">{"// the task: add a stock check before checkout"}</span>
          {"\n"}
          <span className="c-com">{"// no code yet, the agent has not started"}</span>
        </pre>
      </Window>
    );
  }

  if (view === "typing") {
    const text = TYPED.slice(0, chars);
    const lines = text.split("\n");
    return (
      <Window title={`${FILE} · ${agent} is writing`} badge={<b className="live-dot">writing</b>}>
        <pre className="code">
          {lines.map((line, i) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: lines are append-only
            <div key={i} className="ln">
              <span className="no">{i + 1}</span>
              <span>
                {highlight(line)}
                {i === lines.length - 1 && <span className="caret" />}
              </span>
            </div>
          ))}
        </pre>
      </Window>
    );
  }

  if (view === "checks") {
    return (
      <Window title="Checks on the pushed branch">
        <ul className="checks">
          {CHECKS.map((name, i) => (
            <li key={name} className={i < checked ? "done" : i === checked ? "run" : ""}>
              <span className="mark">{i < checked ? "✓" : i === checked ? "…" : ""}</span>
              {name}
            </li>
          ))}
        </ul>
      </Window>
    );
  }

  const refused = view === "refused";
  const merged = view === "merged";
  return (
    <Window
      title={`${FILE} · before and after`}
      badge={
        <b className={refused ? "pill bad" : merged ? "pill ok" : "pill"}>
          {refused ? "refused · epoch 1 is stale" : merged ? "merged" : "+9 −1 · checks green"}
        </b>
      }
    >
      <div className={refused ? "diff refused" : "diff"}>
        <div>
          <h5>Before</h5>
          <pre className="code">
            {BEFORE.map((line, i) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: static snippet
              <div key={i} className={i === 2 ? "ln del" : "ln"}>
                <span className="no">{i === 2 ? "−" : ""}</span>
                <span>{highlight(line)}</span>
              </div>
            ))}
          </pre>
        </div>
        <div>
          <h5>After</h5>
          <pre className="code">
            {AFTER.map((line, i) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: static snippet
              <div key={i} className={i >= 2 && i <= 6 ? "ln add" : i >= 8 && i <= 12 ? "ln add" : "ln"}>
                <span className="no">{(i >= 2 && i <= 6) || (i >= 8 && i <= 12) ? "+" : ""}</span>
                <span>{highlight(line)}</span>
              </div>
            ))}
          </pre>
        </div>
      </div>
      {view === "diff" && (
        <div className="review-bar">
          <span>claude-ada proposes this change · 1 approval required</span>
          <button type="button" className="button small" onClick={onApprove}>
            Approve and merge
          </button>
        </div>
      )}
    </Window>
  );
}
