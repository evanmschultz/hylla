/**
 * ConceptPane — the graph window's concept-group surface.
 *
 * A concept group is a concept node plus every node with an `expresses` edge
 * pointing at it (`hylla_search::analytics::concept_group`). Membership is an
 * embeddings prefilter plus an LLM pairwise verdict, so members MAY SHARE NO
 * EDGES. That is why nothing here says "community": that word denotes a
 * topological construct this workspace does not implement, and it stays
 * reserved (SPEC §4.20.1). The pane's own footer says so in plain words,
 * because a reader who assumes "linked together" reads every row wrong.
 *
 * THE WIRE `summary` IS THE SLUG, NOT A SUMMARY. No summary predicate is
 * persisted on a concept node, so `ConceptGroup.summary` re-reports
 * `ConceptGroup.slug` (that field's own rustdoc says so). Presenting it as a
 * description would fabricate grounding, so this pane reads the SLUG and
 * renders it as a label; the raw slug rides the row's `title`.
 *
 * WHERE IT SITS, and why that is not a free choice. Three prior attempts died
 * on occlusion: one covered the search pane and four HUD counter rows, one
 * replaced that with a full-window sheet covering more. The anchor below is
 * measured against the other fixed surfaces rather than guessed:
 *  - `top-28` clears the search pane, whose box ends at y=110 at every width.
 *  - `sm:left-[17.5rem]` clears the artifact picker (x ends 272 at `sm`+);
 *    below `sm` that picker collapses to a toggle, so the pane takes the width.
 *  - at `sm`+ the pane is 20rem wide from x=280, which ends left of the node
 *    inspector's right dock (`md:w-80`, x=960 at 1280) and right of the HUD
 *    column (x ends 224) — so neither can be covered at any height.
 *  - below `sm` the HUD IS underneath, and its height moves (a running layout
 *    adds a row, its disclosure opens in flow). So below `sm` the pane is NOT
 *    positioned here: GraphCanvas stacks it above the HUD in one flex column,
 *    and `shrink min-h-0` lets it yield the space the HUD takes.
 * At rest the top edge clears the search pane by 2px, which is enough for a
 * box whose idle height is fixed — but a search that RETURNS RESULTS grows
 * down into this space. Hence `z-10` against the search pane's `z-20`: results
 * paint OVER concepts, never under. Searching is the more urgent intent, and
 * the alternative is a list half-hidden behind another list.
 * `app/tests/e2e/concept-pane.spec.ts` re-derives every one of those boxes at
 * 375/768/1280 and fails on any intersection, so the claim is executed rather
 * than asserted here.
 *
 * NO NEW BACKEND SURFACE. The groups ride `graph_view`'s existing
 * `concept_groups` field, which is already in the remote RPC relay table
 * (`app/src-tauri/src/modules/remote/rpc/cmd_hylla.rs`, `hylla_graph_view`), so
 * the phone gets this data by construction. A bespoke Tauri command was the
 * second attempt's defect: it never reached that table and the phone silently
 * could not fetch concepts.
 */

import type { ConceptGroup, NodeId } from "@/lib/hylla";
import { useMemo, useState } from "react";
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
export function ConceptPane({
  focusNode,
}: ConceptPaneProps): React.ReactElement {
  const view = useGraphStore((s) => s.view);
  const select = useGraphStore((s) => s.select);
  const selection = useGraphStore((s) => s.selection);
  const [open, setOpen] = useState<NodeId | null>(null);

  const groups: ConceptGroup[] = view?.concept_groups ?? [];

  // Concept groups are CORPUS-wide while the view is one scope, so a member can
  // legitimately be absent from this canvas. Knowing which is what lets the row
  // say "not in this view" instead of silently failing to fly anywhere.
  const inView = useMemo(
    () => new Map((view?.nodes ?? []).map((n) => [n.id, n.name])),
    [view],
  );

  return (
    <section
      // SCROLL OWNERSHIP: the LIST scrolls, the pane does not. A pane-level
      // scroll takes the heading and the footer with it, and the footer is the
      // line that stops every row being read as "these call each other" — at
      // 375x667 the cap is ~147px, so that line leaves the screen immediately.
      // `min-h-0` is what lets the list actually shrink inside the flex column.
      className="pointer-events-auto relative z-10 flex max-h-[22dvh] min-h-0 shrink flex-col gap-1 overflow-hidden rounded-md border bg-background/90 px-3 py-2 text-xs shadow-sm backdrop-blur sm:absolute sm:top-28 sm:left-[17.5rem] sm:max-h-[60dvh] sm:w-80"
      aria-label="Concepts"
      data-testid="concept-pane"
    >
      {/* A real heading, so the name a screen reader announces is the word on
          screen. */}
      <h2 className="shrink-0 font-semibold uppercase text-muted-foreground">
        Concepts
      </h2>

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
            const expanded = open === group.concept_id;
            return (
              <li key={group.concept_id}>
                <button
                  type="button"
                  aria-expanded={expanded}
                  aria-controls={listId}
                  title={group.slug}
                  onClick={() => setOpen(expanded ? null : group.concept_id)}
                  className="flex w-full items-center gap-2 rounded-sm px-1 py-1 text-left hover:bg-accent focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
                  data-testid="concept-row"
                  data-slug={group.slug}
                >
                  <span
                    aria-hidden="true"
                    className="shrink-0 text-muted-foreground"
                  >
                    {expanded ? "▾" : "▸"}
                  </span>
                  <span className="min-w-0 flex-1 truncate font-medium">
                    {conceptLabel(group.slug)}
                  </span>
                  <span className="shrink-0 text-muted-foreground">
                    {group.members.length}
                  </span>
                </button>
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
                          title={member}
                          aria-current={
                            selection === member ? "true" : undefined
                          }
                          className="flex w-full flex-col items-start rounded-sm px-1 py-1 text-left hover:bg-accent focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring aria-[current]:bg-accent"
                          data-testid="concept-member"
                          data-node-id={member}
                        >
                          <span className="w-full truncate font-medium">
                            {leaf}
                          </span>
                          <span className="w-full truncate text-muted-foreground">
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
  );
}
