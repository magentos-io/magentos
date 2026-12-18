import { useEffect, useRef } from "react";
import { freshNeeds, needHeadline, needKey, titleWith } from "@/domain/attention";
import { useWorkspace } from "@/workspace/context";
import { notifyWanted } from "./notify-pref";
import { useAttention } from "./use-attention";

/** At most this many notifications at once: a burst becomes a few, not a flood. */
const MAX_AT_ONCE = 3;

/**
 * Tells the operator what waits while they are on another page or tab: the
 * count in the tab's title, and, when they opted in and the tab is hidden, a
 * browser notification for each need that is new. Draws nothing.
 */
export function Notifier() {
  const needs = useAttention();
  const { agentName } = useWorkspace();
  const base = useRef<string | null>(null);
  const seen = useRef<Set<string> | null>(null);

  useEffect(() => {
    base.current ??= document.title;
    document.title = titleWith(needs.length, base.current);
  }, [needs.length]);
  useEffect(
    () => () => {
      if (base.current) document.title = base.current;
    },
    [],
  );

  useEffect(() => {
    // What waited when the page opened is not news.
    if (seen.current === null) {
      seen.current = new Set(needs.map(needKey));
      return;
    }
    const fresh = freshNeeds(needs, seen.current);
    // What was answered leaves the set, so it is news again if it comes back.
    seen.current = new Set(needs.map(needKey));
    if (fresh.length === 0 || !document.hidden || !notifyWanted()) return;
    for (const need of fresh.slice(0, MAX_AT_ONCE)) {
      const holder = need.lease?.holder_id;
      new Notification(needHeadline(need, holder ? agentName(holder) : undefined), {
        tag: needKey(need),
      });
    }
  }, [needs, agentName]);

  return null;
}
