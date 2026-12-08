import { useState } from "react";
import { newIdempotencyKey } from "@/api/idempotency";

/**
 * One idempotency key per intent (an operation and what it acts on, such as
 * `repository:<project>:<owner/name>`), kept while the component is mounted:
 * a retry of the same intent after a lost answer reuses its key, so nothing is
 * created twice, while a different intent gets a fresh one.
 */
export function useIntentKeys() {
  const [store] = useState(() => new Map<string, string>());
  return (operation: string, intent: string) => {
    const id = `${operation}\u0000${intent}`;
    let key = store.get(id);
    if (!key) {
      key = newIdempotencyKey(operation);
      store.set(id, key);
    }
    return key;
  };
}

export type KeyFor = ReturnType<typeof useIntentKeys>;
