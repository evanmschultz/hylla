/**
 * Opens a node's source in the editor: the core says where the file is and
 * which lines the node spans, and the editor's route opens them. The graph
 * builds no path of its own.
 */

import {
  createHyllaClient,
  type HyllaClient,
  type NodeId,
  type NoSourceReason,
} from "@/lib/hylla";
import { useSourceOpener } from "@/modules/editor/lib/sourceOpener";
import * as React from "react";
import { useGraphStore } from "./store";

/** Opens node `id`'s source; resolves the reason when it has none, else `null`. */
export type OpenNodeSource = (id: NodeId) => Promise<NoSourceReason | null>;

/**
 * The open for the graph's scope, or `null` where no editor is mounted or no
 * scope is chosen yet: a caller then offers nothing to open.
 */
export function useOpenNodeSource(client?: HyllaClient): OpenNodeSource | null {
  const open = useSourceOpener((s) => s.open);
  const scope = useGraphStore((s) => s.scope);
  return React.useMemo(() => {
    if (open === null || scope === null) return null;
    return async (id) => {
      const source = await (client ?? createHyllaClient()).nodeSource(
        scope,
        id,
      );
      if (source.kind === "no_source") return source.reason;
      open(source.absolute_path, source.start_line, source.end_line);
      return null;
    };
  }, [open, scope, client]);
}

/** What the info box says for each reason a node has no source. */
export const NO_SOURCE_WORDS: Record<NoSourceReason, string> = {
  no_locator: "No source: this node is not part of a file.",
  no_root: "No source: no folder on this computer holds this node's file.",
  outside_root: "No source: this node's file is outside its folder.",
  unreachable_path:
    "Can't reach this node's file: a link on its path leads nowhere or cannot be read.",
};
