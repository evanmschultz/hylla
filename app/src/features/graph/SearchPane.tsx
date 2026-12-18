/**
 * SearchPane — the graph window's search-first surface. A query
 * box + a kind facet select drive {@link useSearch}; a hit click selects
 * the node in {@link useGraphStore} AND asks the renderer to focus it, so
 * search is the primary way to NAVIGATE the corpus (not just list it).
 *
 * It has no renderer-context dependency: GraphCanvas supplies a narrow
 * `focusNode(id): boolean` capability and owns the imperative cosmos instance.
 *
 * The list closes after any pick, so it never covers the node it just
 * brought into view; it closes too on Escape, on a press outside the box, and
 * when focus leaves the field, its kind filter and its list. Focusing or
 * clicking the field opens it again. A hit the view does not draw (a kind the
 * view filters out) selects its nearest container the view does draw, and a
 * line under the field says so; with no such container the hit is selected
 * alone and the line says nothing is drawn to show. In a
 * frame the field sits in the bar or the wide band's search row, the kind
 * filter in its own place beside it (on the phone, the bar's second row), and
 * the list opens under the row.
 *
 * NO SILENT CAPS: a truncated result page shows an explicit
 * load-more with honest counts; a drained page shows none. An answer marked
 * `limited` (its meaning search could not run) says so in one line, with
 * the cause and the count of nodes with no vector when there is one. Empty results render
 * an explicit empty state (never a blank panel), and a backend failure surfaces
 * as a `[role="alert"]`/`[data-tone="error"]` node, never console-only.
 *
 * A ROW EARNS ITS INK BY DISTINGUISHING ITSELF (RULE ZERO). Name and kind alone
 * repeat — a real query answers with rows sharing a name, a kind AND a file — so
 * each row also carries WHERE it is, and anything constant across the whole page
 * is dropped rather than shown. The location comes from the `NodeId`, which IS
 * the path (`hylla_model::ids`); nothing here needs a wider wire type.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Fold } from "@/components/ui/fold-bar";
import { Input } from "@/components/ui/input";
import { Spinner } from "@/components/ui/spinner";
import type { NodeId } from "@/lib/hylla";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useGraphBar, useGraphHosts, useGraphLayout } from "./graphLayout";
import {
  type HitWhereParts,
  hitWhere,
  markRuns,
  sharedArtifact,
} from "./hitLocation";
import { isComposingKey } from "./stage";
import { useGraphStore, viewNames } from "./store";
import { useSearch } from "./useSearch";

/** Sentinel select value for a cleared facet — `<select>` options need a real
 * string, so "any" maps to `null` at the {@link useSearch} seam. */
const ANY = "__any__";

/**
 * A hit's location, split so the SHARED leading directories can give way under
 * width pressure while the trailing segment — the one that differs between two
 * otherwise identical rows — never does.
 */
function HitWhere({ head, tail }: HitWhereParts): React.ReactElement {
  return (
    <span
      className="flex w-full min-w-0 text-small text-muted-foreground"
      data-testid="search-hit-where"
    >
      {head !== "" && <span className="truncate opacity-70">{head}</span>}
      <span className="shrink-0 text-foreground/80">{tail}</span>
    </span>
  );
}

/**
 * The hit's name with the query's literal occurrences marked.
 *
 * A mark says "your term is here"; its ABSENCE says nothing, because the
 * backend also matches content this row never displays.
 */
function HitName({
  name,
  query,
}: {
  name: string;
  query: string;
}): React.ReactElement {
  // A run's character offset is its identity: the runs partition one string, so
  // no two can start at the same place and none can reorder.
  let offset = 0;
  const runs = markRuns(name, query).map((run) => {
    const at = offset;
    offset += run.text.length;
    return { ...run, at };
  });
  return (
    <span className="min-w-0 flex-1 truncate text-body">
      {runs.map((run) =>
        run.matched ? (
          <mark
            key={run.at}
            className="rounded-xs bg-primary/25 text-foreground"
          >
            {run.text}
          </mark>
        ) : (
          <span key={run.at}>{run.text}</span>
        ),
      )}
    </span>
  );
}

/**
 * The graph window's search + focus panel. The kind facet's options are derived
 * from what is actually present (kinds in the current view + returned hits) rather
 * than a speculative hardcoded set — it only ever offers a value that can match.
 * In the flow layout the drawn flow's kinds take the view's place: the flow
 * draws no view, and the view's kinds change while the map loads.
 *
 * NO language facet: the live storage adapter has
 * no language column and returns a typed "language filter not supported" error on
 * any non-null `language`, and every real {@link SearchHit.language} is `null` — a
 * language `<select>` could only ever offer "Any" or 500 the backend. Shipping it
 * would be a dead/hazardous control, so it is omitted until the adapter grows a
 * language column (the `SearchParams.language` seam stays wired, always `null`).
 */
export interface SearchPaneProps {
  /** Shows a node on the canvas. With no canvas (the flow layout) a hit
   * selects its own node, as the flow reads any node by id. */
  focusNode?: (id: NodeId) => boolean;
  /** Drawn in a row of the frame: the bar or the wide band's search row,
   * with its list under the row. */
  inBar?: boolean;
  /** The kinds of the drawn flow's nodes, given while the flow layout is
   * shown: the kind filter then offers these and the hits' kinds, never the
   * view's. */
  flowKinds?: readonly string[];
  onKindChange?: (kind: string | null) => void;
}

/**
 * The nearest container of `id` the view holds: `id` itself when it is
 * there, else the longest prefix of it, cut at a `/`, that names a node of
 * the view. Null when none does.
 */
export function nearestInView(
  id: NodeId,
  inView: (id: NodeId) => boolean,
): NodeId | null {
  let at = id;
  while (at !== "") {
    if (inView(at)) return at;
    const cut = at.lastIndexOf("/");
    if (cut <= 0) return null;
    at = at.slice(0, cut);
  }
  return null;
}

/**
 * What a pick that did not land on its own node says: the part shown in its
 * place, or that nothing is drawn to show.
 */
export function pickWords(
  container: NodeId | null,
  shown: boolean,
  names: Pick<ReadonlyMap<NodeId, string>, "get">,
): string {
  if (container === null || !shown)
    return "Not drawn in this view; selected, with nothing to show on the canvas.";
  return `Not drawn in this view; showing ${
    names.get(container) ?? container
  }, which holds it.`;
}

export function SearchPane({
  focusNode,
  inBar = false,
  flowKinds,
  onKindChange,
}: SearchPaneProps): React.ReactElement {
  const scope = useGraphStore((s) => s.scope);
  const view = useGraphStore((s) => s.view);
  const select = useGraphStore((s) => s.select);

  const selection = useGraphStore((s) => s.selection);

  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<string>(ANY);
  /** What the last pick could not show on the canvas, said in a line under
   * the field once the list has closed; null when the pick landed on its
   * node. `selected` is the node the pick selected: the line goes once the
   * selection moves on. */
  const [pickNote, setPickNote] = useState<{
    readonly selected: NodeId;
    readonly words: string;
  } | null>(null);
  /** The list shows until a pick, Escape, or focus or a press outside. */
  const [listOpen, setListOpen] = useState(true);
  /** A press inside the box is under way: the blur it causes (WebKit focuses
   * no button on a click) is not focus leaving the box. */
  const pressingRef = useRef(false);
  const bar = useGraphBar();
  const phone = useGraphLayout().band === "phone";
  /** Where the kind filter is drawn, apart from the field, in a frame. */
  const kindHost = useGraphHosts()?.kind ?? null;
  const sectionRef = useRef<HTMLElement | null>(null);
  // A press outside the box, its kind filter and its list closes the list, as
  // a popover's does.
  useEffect(() => {
    if (!listOpen) return;
    const onPress = (event: PointerEvent): void => {
      const target = event.target;
      if (
        target instanceof Node &&
        (sectionRef.current?.contains(target) || kindHost?.contains(target))
      )
        return;
      setListOpen(false);
    };
    document.addEventListener("pointerdown", onPress, { capture: true });
    return () =>
      document.removeEventListener("pointerdown", onPress, { capture: true });
  }, [listOpen, kindHost]);
  // A press ends at its release, wherever that is.
  useEffect(() => {
    const release = (): void => {
      pressingRef.current = false;
    };
    window.addEventListener("pointerup", release, { capture: true });
    window.addEventListener("pointercancel", release, { capture: true });
    return () => {
      window.removeEventListener("pointerup", release, { capture: true });
      window.removeEventListener("pointercancel", release, { capture: true });
    };
  }, []);
  /** Whether `node` is the box: its field, its list or its kind filter. */
  const inBox = (node: unknown): boolean =>
    node instanceof Node &&
    (sectionRef.current?.contains(node) === true ||
      kindHost?.contains(node) === true);
  // The line about the last pick goes once the selection moves on.
  useEffect(() => {
    if (pickNote !== null && selection !== pickNote.selected) setPickNote(null);
  }, [selection, pickNote]);
  const { viewIds, viewKinds } = useMemo(() => {
    if (view && "compact" in view)
      return { viewIds: viewNames(view), viewKinds: view.kindNames };
    const viewIds = new Map<NodeId, string>();
    const viewKinds = new Set<string>();
    for (const n of view?.nodes ?? []) {
      viewIds.set(n.id, n.name);
      viewKinds.add(n.kind);
    }
    return { viewIds, viewKinds };
  }, [view]);

  const {
    status,
    loadingMore,
    hits,
    nextCursor,
    truncated,
    error,
    query: resultQuery,
    limited,
    submit,
    loadMore,
  } = useSearch();

  // Kind options: distinct kinds visible in the current view, or in the drawn
  // flow while the flow layout is shown, PLUS any kind seen in results (a
  // hit's kind may be filtered out of the decl-level view). Sorted for stable,
  // scannable ordering.
  const kindOptions = useMemo(() => {
    const set = new Set<string>(flowKinds ?? viewKinds);
    for (const h of hits) set.add(h.kind);
    return [...set].sort();
  }, [flowKinds, viewKinds, hits]);

  // A chosen kind the options no longer offer (the drawn flow changed and no
  // hit holds it) reads and searches as any kind, never as a hidden filter.
  // While a search is in flight its hits are empty, so the choice holds then.
  const chosenKind =
    kind === ANY || status === "loading" || kindOptions.includes(kind)
      ? kind
      : ANY;

  // Commit the map mask with the menu, before the next dense frame.
  useLayoutEffect(() => {
    onKindChange?.(chosenKind === ANY ? null : chosenKind);
  }, [chosenKind, onKindChange]);

  // Debounced re-search on ANY input/facet/scope change. `submit` is stable, so
  // this fires purely on the actual inputs (never a re-subscribe loop). `language`
  // is pinned null — the adapter can't filter on it (see file docstring).
  useEffect(() => {
    submit({
      query,
      kind: chosenKind === ANY ? null : chosenKind,
      language: null,
      scope,
    });
    setPickNote(null);
  }, [query, chosenKind, scope, submit]);

  /**
   * Select the hit in the store AND fly the camera to it, then close the list.
   * A node the view does not draw (kind-filtered out) still selects (the
   * inspector can open it), and the line under the field says what the canvas
   * shows instead, never silently nothing.
   */
  function focusHit(id: NodeId): void {
    if (focusNode === undefined) {
      select(id);
      setListOpen(false);
      setPickNote(null);
      return;
    }
    const container = nearestInView(id, (at) => viewIds.has(at));
    const target = container ?? id;
    select(target);
    const shown = focusNode(target);
    setListOpen(false);
    setPickNote(
      container === id && shown
        ? null
        : {
            selected: target,
            words: pickWords(container, shown, viewIds),
          },
    );
  }

  // The artifact key is dropped only while every row carries the SAME one: a
  // constant column cannot separate two rows, and it costs the width the
  // segment that can separate them needs.
  const hideArtifact = useMemo(
    () => sharedArtifact(hits.map((h) => h.id)) !== null,
    [hits],
  );

  const showEmpty = status === "loaded" && hits.length === 0;
  // In the bar, a box opened from the bar closes the list: one thing open.
  const showList =
    listOpen &&
    (!inBar || bar.open === null) &&
    (status === "error" ||
      status === "loading" ||
      showEmpty ||
      hits.length > 0);

  const kindFilter = (
    <label className={kindHost === null ? "block" : "w-full min-w-0"}>
      <span className="sr-only">Filter by kind</span>
      <select
        value={chosenKind}
        onChange={(e) => {
          setKind(e.target.value);
          setListOpen(true);
        }}
        onKeyDown={(e) => {
          if (e.key === "Escape" && !isComposingKey(e.nativeEvent))
            setListOpen(false);
        }}
        aria-label="Filter by kind"
        data-testid="search-kind"
        className="h-9 w-full rounded-md border border-input bg-transparent px-2 text-label"
      >
        {/* The phone's row leaves the filter about four letters: the short
          word in sight, the whole one read. */}
        <option value={ANY} aria-label="Any kind">
          {phone ? "Any" : "Any kind"}
        </option>
        {kindOptions.map((k) => (
          <option key={k} value={k}>
            {k}
          </option>
        ))}
      </select>
    </label>
  );

  return (
    <section
      className={
        inBar
          ? "flex min-w-0 flex-1 items-center gap-1"
          : "pointer-events-auto absolute top-3 left-1/2 z-20 flex w-[calc(100%-1.5rem)] max-w-md -translate-x-1/2 flex-col gap-2 rounded-md border border-border bg-background/95 p-2 shadow-lg backdrop-blur"
      }
      ref={sectionRef}
      onPointerDown={() => {
        pressingRef.current = true;
      }}
      onBlur={(event) => {
        if (pressingRef.current || inBox(event.relatedTarget)) return;
        setListOpen(false);
      }}
      aria-label="Search the graph"
      data-testid="search-pane"
      data-in-bar={inBar}
    >
      <Input
        type="search"
        value={query}
        onChange={(e) => {
          setQuery(e.target.value);
          setListOpen(true);
          if (inBar) bar.setOpen(null);
        }}
        onFocus={() => {
          setListOpen(true);
          if (inBar) bar.setOpen(null);
        }}
        onClick={() => setListOpen(true)}
        className={inBar ? "min-w-0 flex-1" : undefined}
        // Esc clears a query first; with the box empty it reaches the graph,
        // which steps back (`data-graph-esc`). An Esc that ends a text
        // composition is the input method's.
        // Esc closes the list; with a query it also clears it and keeps the
        // key. With no query the key goes on to the graph.
        onKeyDown={(e) => {
          if (e.key !== "Escape" || isComposingKey(e.nativeEvent)) return;
          setListOpen(false);
          if (query === "") return;
          e.preventDefault();
          setQuery("");
        }}
        data-graph-esc=""
        placeholder="Search nodes…"
        aria-label="Search query"
        data-testid="search-input"
      />

      {kindHost === null ? kindFilter : createPortal(kindFilter, kindHost)}

      {!showList && pickNote !== null && (
        <p
          className={
            inBar
              ? "absolute top-full right-2 left-2 z-50 mt-1 max-w-md rounded-md border border-border bg-popover px-2 py-1 text-small text-popover-foreground shadow-lg"
              : "px-1 text-small text-muted-foreground"
          }
          role="status"
          data-testid="search-pick-note"
        >
          {pickNote.words}
        </p>
      )}

      {showList && (
        <div
          className={
            inBar
              ? "absolute top-full right-2 left-2 z-50 mt-1 flex max-w-md flex-col gap-2 rounded-md border border-border bg-popover p-2 text-popover-foreground shadow-lg"
              : "contents"
          }
          data-testid="search-list"
        >
          {status === "error" && error !== null && (
            <Alert
              variant="destructive"
              data-tone="error"
              data-testid="search-error"
            >
              <AlertTitle>{error.title}</AlertTitle>
              {/* One idea per line, action last, jargon behind a disclosure (RULE ZERO). */}
              <AlertDescription className="flex flex-col gap-1">
                <span>{error.what}</span>
                <span>{error.next}</span>
                <Fold
                  title="Technical detail"
                  className="mt-1"
                  labelClassName="text-label"
                >
                  <span
                    className="block text-small break-all"
                    data-testid="search-error-detail"
                  >
                    {error.detail}
                  </span>
                </Fold>
              </AlertDescription>
            </Alert>
          )}

          {status === "loading" && (
            <div
              className="flex items-center gap-2 px-1 py-2 text-body text-muted-foreground"
              role="status"
            >
              <Spinner className="size-4" /> Searching…
            </div>
          )}

          {showEmpty && (
            <p
              className="px-1 py-2 text-body text-muted-foreground"
              role="status"
              data-testid="search-empty"
            >
              No matches for “{resultQuery}”.
            </p>
          )}

          {status === "loaded" && limited !== null && (
            <p
              className="px-1 text-small text-muted-foreground"
              role="status"
              data-testid="search-limited"
            >
              {limited.message}
            </p>
          )}

          {hits.length > 0 && (
            <>
              <p
                className="px-1 text-small text-muted-foreground"
                data-testid="search-count"
              >
                {hits.length} result{hits.length === 1 ? "" : "s"}
                {nextCursor !== null
                  ? " (more available)"
                  : truncated
                    ? " (truncated)"
                    : " (all)"}
              </p>
              <ul
                className="max-h-72 overflow-y-auto"
                aria-label="Search results"
                data-testid="search-results"
              >
                {hits.map((hit) => {
                  const where = hitWhere(hit.id, hit.name, hideArtifact);
                  return (
                    <li key={hit.id}>
                      <button
                        type="button"
                        onClick={() => focusHit(hit.id)}
                        className="flex w-full flex-col items-start gap-0.5 rounded-sm px-2 py-1.5 text-left hover:bg-accent focus-visible:bg-accent focus-visible:outline-none"
                        data-testid="search-hit"
                        data-node-id={hit.id}
                        aria-label={`${hit.name}, ${hit.kind}, in ${where.head}${where.tail}`}
                      >
                        <span className="flex w-full min-w-0 items-baseline gap-2">
                          <HitName name={hit.name} query={resultQuery} />
                          <span className="shrink-0 text-small text-muted-foreground">
                            {hit.kind}
                          </span>
                        </span>
                        <HitWhere head={where.head} tail={where.tail} />
                      </button>
                    </li>
                  );
                })}
              </ul>
              {nextCursor !== null && (
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  onClick={loadMore}
                  disabled={loadingMore}
                  data-testid="search-load-more"
                >
                  {loadingMore ? "Loading…" : "Load more"}
                </Button>
              )}
            </>
          )}
        </div>
      )}
    </section>
  );
}
