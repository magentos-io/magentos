import { useMemo } from "react";
import { useWaiting } from "@/api/waiting";
import { useAtelier } from "@/components/atelier/AtelierProvider";
import { type Need, needsYou } from "@/domain/attention";

/** What waits on the operator in the project shown, most urgent first: the Atelier's "Your move". */
export function useAttention(): Need[] {
  const { tasks, changes, now } = useAtelier();
  const waiting = useWaiting(now);
  return useMemo(() => needsYou(tasks, changes, now, waiting), [tasks, changes, now, waiting]);
}
