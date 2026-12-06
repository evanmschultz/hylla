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
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import * as React from "react";
import { useGraphStore } from "./store";

/** Opens node `id`'s source; resolves the reason when it has none, else `null`. */
export type OpenNodeSource = (id: NodeId) => Promise<NoSourceReason | null>;

/**
 * The open for the graph's scope, or `null` where no editor is mounted, no
 * scope is chosen yet, or the scope is the corpus, which has no checkout to
 * hold a node's file: a caller then offers nothing to open.
 */
export function useOpenNodeSource(client?: HyllaClient): OpenNodeSource | null {
  const open = useSourceOpener((s) => s.open);
  const scope = useGraphStore((s) => s.scope);
  return React.useMemo(() => {
    if (open === null || scope === null || scope === "Corpus") return null;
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

/** What the last open of a node's source said. */
export interface SourceNote {
  readonly words: string;
  /** The core said the node has no source: the offer is off until the graph
   * moves. */
  readonly refused: boolean;
}

/** The offer to open one node's source, as the info box and the flow's strip
 * show it. */
export interface NodeSourceAction {
  /** Opens the node's source; null where nothing is offered. */
  readonly open: (() => void) | null;
  /** What the last open of this node said, while it holds. */
  readonly note: SourceNote | null;
}

/**
 * The offer to open node `id`'s source. The phone has no checkout to open a
 * file from, so it is offered nothing; nor is a place with no editor or no
 * scope. What an open said holds for that node, in that scope, at that head,
 * so a new ingest lets the person try again.
 */
export function useNodeSourceAction(
  id: NodeId | null,
  client?: HyllaClient,
): NodeSourceAction {
  const openSource = useOpenNodeSource(client);
  const head = useGraphStore((s) => s.head);
  const [last, setLast] = React.useState<{
    for: NodeId;
    via: OpenNodeSource;
    at: typeof head;
    note: SourceNote;
  } | null>(null);
  const open = React.useCallback(() => {
    if (openSource === null || id === null) return;
    const asked = id;
    const at = head;
    const said = (note: SourceNote) =>
      setLast({ for: asked, via: openSource, at, note });
    // A new try drops the last one's note, so a later open that works shows
    // no old error.
    setLast(null);
    openSource(asked).then(
      (reason) => {
        if (reason !== null)
          said({ words: NO_SOURCE_WORDS[reason], refused: true });
      },
      (err: unknown) =>
        said({
          words: `Can't open the source: ${err instanceof Error ? err.message : String(err)}`,
          refused: false,
        }),
    );
  }, [openSource, id, head]);
  const note =
    last !== null &&
    last.for === id &&
    last.via === openSource &&
    last.at === head
      ? last.note
      : null;
  const offered = openSource !== null && id !== null && !isPhoneBuild();
  return { open: offered ? open : null, note };
}

/** What the info box says for each reason a node has no source. */
export const NO_SOURCE_WORDS: Record<NoSourceReason, string> = {
  no_locator: "No source: this node is not part of a file.",
  no_root: "No source: no folder on this computer holds this node's file.",
  outside_root: "No source: this node's file is outside its folder.",
  unreachable_path:
    "Can't reach this node's file: a link on its path leads nowhere or cannot be read.",
};
