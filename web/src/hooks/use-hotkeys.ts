import { useEffect, useRef } from "react";

function typing(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return (
    target.isContentEditable ||
    target.tagName === "INPUT" ||
    target.tagName === "TEXTAREA" ||
    target.tagName === "SELECT"
  );
}

/**
 * Single-key shortcuts such as `j`, and two-key sequences such as `g o`.
 * Keys pressed while typing in a field, or with Ctrl, Alt, or Meta, are
 * ignored, and so is everything while a dialog is open.
 */
export function useHotkeys(bindings: Record<string, () => void>, enabled = true) {
  const latest = useRef(bindings);
  latest.current = bindings;

  useEffect(() => {
    if (!enabled) return;
    let prefix: string | null = null;
    let timer: ReturnType<typeof setTimeout> | null = null;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.ctrlKey || event.altKey || event.metaKey || typing(event.target)) return;
      // Enter on a focused button or link already activates it.
      if (
        event.key === "Enter" &&
        event.target instanceof HTMLElement &&
        event.target.closest("a,button")
      ) {
        return;
      }
      if (document.querySelector("[role=dialog],[role=alertdialog]")) return;
      // Bindings name keys in lower case: `j`, `enter`, `escape`, and " " for Space.
      const key = event.key.toLowerCase();
      const sequence = prefix ? `${prefix} ${key}` : key;
      const action = latest.current[sequence];
      if (action) {
        event.preventDefault();
        prefix = null;
        action();
        return;
      }
      const startsSequence = Object.keys(latest.current).some((binding) =>
        binding.startsWith(`${key} `),
      );
      prefix = startsSequence && !prefix ? key : null;
      if (timer) clearTimeout(timer);
      if (prefix) timer = setTimeout(() => (prefix = null), 1200);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("keydown", onKeyDown);
      if (timer) clearTimeout(timer);
    };
  }, [enabled]);
}
