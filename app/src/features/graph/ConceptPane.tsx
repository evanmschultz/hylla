/**
 * ConceptPane — the graph window's concept-group surface.
 *
 * A concept group is a concept node plus every node with an `expresses` edge
 * pointing at it (`hylla_search::analytics::concept_group`). Membership is an
 * embeddings prefilter plus an LLM pairwise verdict, so members MAY SHARE NO
 * EDGES. That is why nothing here says "community": that word denotes a
 * topological construct this workspace does not implement, and it stays
 * reserved. The pane's own footer says so in plain words,
 * because a reader who assumes "linked together" reads every row wrong.
 *
 * THE ROW IS LABELLED FROM THE SLUG; the raw slug is on the row only as
 * `data-slug`. `ConceptGroup.summary`, the concept's grounded sentence, shows
 * as plain text under the label while the row is open. A group the wire marks
 * `summary_missing` says "No summary yet." there instead; an empty summary
 * without that mark shows nothing.
 *
 * WHERE IT SITS, by the graph's layout band (`graphLayout.ts`): a box in the
 * wide band's docked column, stacked under the artifact picker and never
 * beside another box; behind its bar button in the narrow and phone bands,
 * over nothing until opened. Without a frame (the inspection preview) it
 * floats at the left of the canvas, clear of the search box above it.
 *
 * NO NEW BACKEND SURFACE. The groups ride `graph_view`'s existing
 * `concept_groups` field, which is already in the remote RPC relay table
 * (`app/src-tauri/src/modules/remote/rpc/cmd_hylla.rs`, `hylla_graph_view`), so
 * the phone gets this data by construction. A bespoke Tauri command was the
 * second attempt's defect: it never reached that table and the phone silently
 * could not fetch concepts.
 */

import { FoldBar } from "@/components/ui/fold-bar";
import type { ConceptGroup, NodeId } from "@/lib/hylla";
import { useMemo, useState } from "react";
import { barBoxId, InHost, useGraphBar, useGraphHosts } from "./graphLayout";
import { idSegments } from "./hitLocation";
import { useGraphStore } from "./store";

/**
 * A slug rendered as words: `money-in-minor-units` → `Money in minor units`.
 *
 * The slug IS the concept's name as minted (`hylla-concept`'s submit handler
 * writes it to `NodeCore::name`), so this is a presentation of real data, never
 * a label invented here.
 */
export function conceptLabel(slug: string): string {
  const words = slug.replace(/[-_]+/g, " ").trim();
  return words === "" ? slug : words[0].toUpperCase() + words.slice(1);
}

/** DOM id of one group's member list — the target its row's `aria-controls` names. */
export function memberListId(conceptId: NodeId): string {
  return `concept-members-${encodeURIComponent(conceptId)}`;
}

/**
 * A member split into the leaf a person reads and the path that locates it.
 *
 * The leaf is the node's NAME when the view holds the node. Concept groups are
 * corpus-wide, so a member can be absent from the view; only then is the leaf
 * read off the id, decoded so a name holding `/` reads as written.
 */
function memberParts(
  id: NodeId,
  name: string | undefined,
): { leaf: string; where: string } {
  const segments = idSegments(id);
  const last = segments.pop();
  return { leaf: name ?? last ?? id, where: segments.join("/") };
}

export interface ConceptPaneProps {
  /** Renderer capability from GraphCanvas; `false` = the node is not on canvas. */
  focusNode: (id: NodeId) => boolean;
}

/**
 * Lists every concept group in the corpus and navigates from one to its
 * members. Clicking a member selects it (opening the inspector) AND asks the
 * renderer to fly to it; a member the current view does not hold still selects,
 * and the row says so rather than appearing to do nothing.
 */
export function ConceptPane({ focusNode }: ConceptPaneProps): React.ReactNode {
  const view = useGraphStore((s) => s.view);
  const select = useGraphStore((s) => s.select);
  const selection = useGraphStore((s) => s.selection);
  const framed = useGraphHosts() !== null;
  // In a frame, the frame keeps which group is open, by slug, so a rebuild
  // that mounts this box again opens the same group; with no frame the box
  // keeps its own.
  const bar = useGraphBar();
  const [own, setOwn] = useState<string | null>(null);
  const open = framed ? bar.openConcept : own;
  const setOpen = framed ? bar.setOpenConcept : setOwn;
  const place = framed
    ? "flex min-h-0 flex-col gap-1"
    : "pointer-events-auto absolute top-28 left-3 z-10 flex max-h-[60%] min-h-0 w-80 flex-col gap-1 overflow-hidden rounded-md border bg-background/90 px-3 py-2 text-body shadow-sm backdrop-blur";

  const groups: ConceptGroup[] = view?.concept_groups ?? [];

  // Concept groups are CORPUS-wide while the view is one scope, so a member can
  // legitimately be absent from this canvas. Knowing which is what lets the row
  // say "not in this view" instead of silently failing to fly anywhere.
  const inView = useMemo(
    () => new Map((view?.nodes ?? []).map((n) => [n.id, n.name])),
    [view],
  );

  return (
    <InHost part="concepts">
      <section
        // SCROLL OWNERSHIP: the LIST scrolls, the pane does not. A pane-level
        // scroll takes the heading and the footer with it, and the footer is the
        // line that stops every row being read as "these call each other" — at
        // 375x667 the cap is ~147px, so that line leaves the screen immediately.
        // `min-h-0` is what lets the list actually shrink inside the flex column.
        id={barBoxId("concepts")}
        className={place}
        aria-label="Concepts"
        data-testid="concept-pane"
      >
        {/* A real heading, so the name a screen reader announces is the word on
          screen. In a frame the box's place draws it, as for every box. */}
        {!framed && (
          <h2 className="shrink-0 text-section text-muted-foreground">
            Concepts
          </h2>
        )}

        {groups.length === 0 ? (
          // An empty box cannot be told from a broken one, so the empty case says
          // which it is in one line.
          <p className="text-muted-foreground" data-testid="concept-pane-empty">
            None in this corpus yet.
          </p>
        ) : (
          <ul
            className="flex min-h-0 flex-1 flex-col gap-1 overflow-y-auto"
            data-testid="concept-list"
          >
            {groups.map((group) => {
              const listId = memberListId(group.concept_id);
              const expanded = open === group.slug;
              return (
                <li key={group.concept_id}>
                  <FoldBar
                    folded={!expanded}
                    onToggle={() => setOpen(expanded ? null : group.slug)}
                    what={`${conceptLabel(group.slug)}, ${group.members.length}`}
                    bodyId={listId}
                    // A whole row of a list that scrolls: its own padding keeps
                    // the focus ring off the words.
                    bleed={false}
                    className="gap-x-2 pl-2"
                    data-testid="concept-row"
                    data-slug={group.slug}
                    // One test id per group, so the row's button is found
                    // again after a rebuild.
                    pressTestId={`concept-row-press-${group.slug}`}
                  >
                    <span className="min-w-0 flex-1 break-words">
                      {conceptLabel(group.slug)}
                    </span>
                    <span className="shrink-0 text-muted-foreground">
                      {group.members.length}
                    </span>
                  </FoldBar>
                  {expanded &&
                    (group.summary_missing ? (
                      <p
                        className="break-words pl-2 text-muted-foreground italic"
                        data-testid="concept-summary-missing"
                      >
                        No summary yet.
                      </p>
                    ) : (
                      group.summary.trim() !== "" && (
                        <p
                          className="break-words pl-2 text-muted-foreground"
                          data-testid="concept-summary"
                        >
                          {group.summary}
                        </p>
                      )
                    ))}
                  {/* ALWAYS rendered, hidden when collapsed: `aria-controls` must
                    name an element that exists, and a conditionally mounted
                    body leaves it dangling — the exact defect a prior attempt
                    shipped. */}
                  <ul
                    id={listId}
                    hidden={!expanded}
                    className="flex flex-col border-l pl-2"
                    data-testid="concept-members"
                  >
                    {group.members.map((member) => {
                      const { leaf, where } = memberParts(
                        member,
                        inView.get(member),
                      );
                      const here = inView.has(member);
                      return (
                        <li key={member}>
                          <button
                            type="button"
                            onClick={() => {
                              select(member);
                              focusNode(member);
                            }}
                            aria-current={
                              selection === member ? "true" : undefined
                            }
                            className="flex w-full flex-col items-start rounded-sm px-1 py-1 text-left hover:bg-accent focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring aria-[current]:bg-accent"
                            data-testid="concept-member"
                            data-node-id={member}
                          >
                            <span className="w-full break-words">{leaf}</span>
                            <span className="w-full break-words text-muted-foreground">
                              {where}
                              {!here && " · not in this view"}
                            </span>
                          </button>
                        </li>
                      );
                    })}
                  </ul>
                </li>
              );
            })}
          </ul>
        )}

        {/* The one fact that stops every row being misread. Members of a concept
          group need share no edge at all. */}
        <p className="shrink-0 text-muted-foreground">
          Grouped by meaning, not by links.
        </p>
      </section>
    </InHost>
  );
}
