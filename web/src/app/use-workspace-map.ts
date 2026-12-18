import { useMemo } from "react";
import { buildMap, type WorkspaceMap } from "@/domain/workspace-map";
import { useWorkspace } from "@/workspace/context";
import { MANIFESTS } from "./manifests";

/** What the signed-in caller may open, and where: the map the shell draws. */
export function useWorkspaceMap(): WorkspaceMap {
  const { can, readsCatalog } = useWorkspace();
  // `can` is a new function when the capabilities change, which is when the map does.
  return useMemo(() => buildMap(MANIFESTS, { can, readsCatalog }), [can, readsCatalog]);
}
