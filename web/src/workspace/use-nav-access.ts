import type { NavAccess } from "@/domain/navigation";
import { DELIVERY_RETRY, SECRET_SET } from "@/gen/ops";
import {
  AGENT_MANAGE,
  ATTEMPT_WATCH,
  CATALOG_MANAGE,
  CODE_READ,
  LOG_READ,
  SHELL_USE,
} from "@/workspace/capabilities";
import { useWorkspace } from "@/workspace/context";

/** What the signed-in caller may open, for the navigation. */
export function useNavAccess(): NavAccess {
  const { can, offers, readsCatalog } = useWorkspace();
  return {
    readsCatalog,
    readsCode: can(CODE_READ),
    managesCatalog: can(CATALOG_MANAGE),
    managesAgents: can(AGENT_MANAGE),
    setsSecrets: offers(SECRET_SET),
    managesSkills: can(CATALOG_MANAGE),
    managesGuardrails: can(CATALOG_MANAGE),
    watchesAttempts: can(ATTEMPT_WATCH),
    readsLog: can(LOG_READ),
    retriesDeliveries: offers(DELIVERY_RETRY),
    usesShell: can(SHELL_USE),
  };
}
