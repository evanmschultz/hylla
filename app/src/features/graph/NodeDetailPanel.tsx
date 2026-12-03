/**
 * Node detail side panel — FE1d. Fetches `client.nodeDetail(scope, id)`
 * (`crates/hylla-fe-api/src/api.rs:58`) on {@link useGraphStore} selection
 * change and renders kind/enrichment/edge lists. Edge rows re-select their
 * peer (`select(peerId)`), letting the panel double as a graph-nav surface
 * without a second round trip through `GraphCanvas`.
 *
 * Shape, by the graph's layout band (`graphLayout.ts`): in the wide band a
 * box 20rem wide at the right edge, as tall as the graph; elsewhere a sheet
 * over the bottom of the graph, full width and at most 45% of its height,
 * with no backdrop. Its header (title, Close, Pin) stays put and only the
 * detail under it scrolls, so the box is never taller than the graph. On the
 * phone the header is one name and one row, and the body keeps at least 60%
 * of the sheet. Where
 * it is a sheet the graph above it stays visible and takes taps: a node under
 * the sheet is panned just above it, so a second tap on the node lands on the
 * canvas and pins it, and a tap on empty canvas clears the selection. Focus
 * is never trapped in the sheet. The sheet exposes the shared selected-node
 * fold action; the canvas shows its own copy in the wide band's docked column. On
 * the phone its buttons are at least 44 px.
 *
 * Pin: a second click on the node pins it, and the panel also carries a Pin
 * button. A node a filter left out of the graph has no chain to show, so its
 * Pin button is off and the panel says why. While pinned the sheet takes the
 * lower half: the canvas frames the pinned chain into the upper half, so the
 * box and the chain are both in view. The wide box already sits at the right
 * from the top. In the flow layout the map is not drawn, so the panel shows
 * no Pin, no fold and no map pin of its own: the flow keeps its own pin.
 * There it offers Go in for a box the flow can go in to: the flow's own
 * double click, for a finger, which has none, and for anyone else.
 *
 * The list of next steps (several nodes one edge away, see `stage.ts`) opens
 * at the top of the panel. Esc, Enter and the arrows belong to the canvas's
 * one window-level key handler; a row of the list takes only Space, as a click.
 *
 * Lifecycle mirrors {@link useGraphData}: an `AbortController` per selection
 * gates post-await store writes (StrictMode double-mount safe — an aborted
 * fetch from a throwaway mount can never land). `selection === null`
 * (nothing picked) renders nothing; `scope === null` (pre-bootstrap) with a
 * selection renders an error box.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Kbd } from "@/components/ui/kbd";
import { Spinner } from "@/components/ui/spinner";
import type { GoIn } from "@/features/flow/FlowPane";
import {
  createHyllaClient,
  type Edge,
  type HyllaClient,
  type NodeDetail,
  type NodeId,
} from "@/lib/hylla";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import * as React from "react";
import { useGraphLayout } from "./graphLayout";
import {
  chooseFromList,
  detailPanelShown,
  type StepList,
  togglePin,
} from "./stage";
import { useGraphStore } from "./store";
import { type SelectedFoldControl, selectedFoldLabel } from "./useFold";
import { NO_SOURCE_WORDS, useOpenNodeSource } from "./useOpenNodeSource";

/** Best-effort human message from an unknown throw (no console-only errors). */
function describeError(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

/** The classes that give a control a finger's size on the phone. */
function touchClass(touch: boolean): string {
  return touch ? "min-h-11 min-w-11" : "";
}

interface EdgeRowProps {
  edge: Edge;
  /** Rows a finger presses: at least 44 px high. */
  touch: boolean;
  /** The panel's current node — used to pick the OTHER endpoint to display. */
  self: NodeId;
  onSelect: (id: NodeId) => void;
}

/** One incoming/outgoing edge: shows the peer id + relation, click re-selects
 * it. A long id wraps, so all of it is in sight. */
function EdgeRow({
  edge,
  touch,
  self,
  onSelect,
}: EdgeRowProps): React.ReactElement {
  const peer = edge.from === self ? edge.to : edge.from;
  const label = edge.relation_kind ?? edge.edge_family;
  return (
    <li>
      <button
        type="button"
        className={`${touch ? "min-h-11" : ""} w-full break-words rounded-sm px-2 py-1 text-left text-body hover:bg-accent focus-visible:outline focus-visible:outline-2 focus-visible:outline-ring`}
        onClick={() => onSelect(peer)}
        data-node-id={peer}
      >
        <span className="text-muted-foreground">{label}</span> {peer}
      </button>
    </li>
  );
}

/** A button's key, in sight beside its label. Its name already says the key
 * (`aria-keyshortcuts`), so a screen reader does not read it twice. */
function KeyHint({ children }: { children: string }): React.ReactElement {
  return (
    <Kbd aria-hidden="true" className="ml-1.5">
      {children}
    </Kbd>
  );
}

/** `code.function_item` → `function item`. */
function shortKind(kind: string): string {
  return kind.replace(/^[^.]+\./, "").replace(/_/g, " ");
}

interface StepListBoxProps {
  list: StepList;
  touch: boolean;
  onChoose: (index: number) => void;
}

/**
 * The nodes one edge up or down when there are several. The active row has
 * focus, so a screen reader reads it as the arrows move; the canvas's key
 * handler moves it, picks it with Enter and closes the list with Esc.
 */
function StepListBox({
  list,
  touch,
  onChoose,
}: StepListBoxProps): React.ReactElement {
  const baseId = React.useId();
  const rows = React.useRef<(HTMLDivElement | null)[]>([]);
  React.useEffect(() => {
    rows.current[list.active]?.focus();
  }, [list.active]);
  return (
    <div
      role="listbox"
      aria-label={`${list.items.length} nodes one edge ${list.dir}. Up and down arrows move, Enter picks, Escape closes.`}
      data-stage-list=""
      data-testid="stage-step-list"
      className="flex max-h-60 flex-col overflow-y-auto rounded-md border"
    >
      {list.items.map((item, index) => (
        <div
          key={item.id}
          id={`${baseId}-${index}`}
          ref={(el) => {
            rows.current[index] = el;
          }}
          role="option"
          tabIndex={-1}
          aria-selected={index === list.active}
          onClick={() => onChoose(index)}
          // Enter and the arrows belong to the graph's one key handler; Space
          // picks the row as a click does.
          onKeyDown={(event) => {
            if (event.key !== " ") return;
            event.preventDefault();
            onChoose(index);
          }}
          className={`${touch ? "min-h-11" : ""} flex cursor-pointer flex-col px-2 py-1 text-left hover:bg-accent focus-visible:outline focus-visible:outline-2 focus-visible:outline-ring aria-selected:bg-accent`}
        >
          <span className="break-words">{item.name}</span>
          <span className="break-words text-small text-muted-foreground">
            {shortKind(item.kind)} · {item.families.join(", ")}
          </span>
        </div>
      ))}
    </div>
  );
}

export interface NodeDetailPanelProps {
  /** Injected client (tests pin an HTTP transport); defaults to auto-detect. */
  client?: HyllaClient;
  /** GraphPage-owned action shared with GraphCanvas's mutually exclusive control. */
  selectedFold: SelectedFoldControl;
  /** Takes the panel's element while it is mounted: the canvas keeps the
   * selection clear of it. */
  sheetRef?: React.Ref<HTMLElement>;
  /** The element focus goes to when the panel closes with focus inside it:
   * the canvas, so the keys keep working where the reader was. */
  returnFocusTo?: () => HTMLElement | null;
  /** The flow layout is shown: the map's Pin and fold act on nothing there. */
  flow?: boolean;
  /** The flow's way in to its selected box; null or left out, none. */
  goIn?: GoIn | null;
}

export type { GoIn };

/** The name a node is titled by: `name`, or with no name the last part of
 * its id, so a title is never empty. */
export function nodeTitle(name: string | undefined, id: string): string {
  if (name !== undefined && name.trim() !== "") return name;
  return (
    id
      .split("/")
      .filter((part) => part !== "")
      .pop() ?? id
  );
}

/** Sets `ref` to `element`, whichever kind of ref it is. */
function setRef(
  ref: React.Ref<HTMLElement> | undefined,
  element: HTMLElement | null,
): void {
  if (typeof ref === "function") ref(element);
  else if (ref != null)
    (ref as React.RefObject<HTMLElement | null>).current = element;
}

/**
 * Selection-driven inspector. Owns its own fetch lifecycle (not routed
 * through {@link useGraphStore} — this data is per-node, not graph-window-
 * wide, so it does not belong in the shared store per the store's own
 * single-writer doc).
 */
export function NodeDetailPanel({
  client,
  selectedFold,
  sheetRef,
  returnFocusTo,
  flow = false,
  goIn = null,
}: NodeDetailPanelProps): React.ReactElement | null {
  const selection = useGraphStore((s) => s.selection);
  const scope = useGraphStore((s) => s.scope);
  const select = useGraphStore((s) => s.select);
  // The store's pin is the map's: the flow layout shows none of it.
  const pinned = useGraphStore((s) => s.pinned) && !flow;
  const list = useGraphStore((s) => s.list);
  const setStage = useGraphStore((s) => s.setStage);
  const pinReach = useGraphStore((s) => s.pinReach);
  const layout = useGraphLayout();
  const touch = layout.band === "phone";
  const returnFocusRef = React.useRef(returnFocusTo);
  returnFocusRef.current = returnFocusTo;
  const elementRef = React.useRef<HTMLElement | null>(null);
  // React lets go of the panel's ref before it takes the panel out of the
  // page, so focus inside it can still be handed on, not dropped to the body.
  const panelRef = React.useCallback(
    (element: HTMLElement | null) => {
      const was = elementRef.current;
      if (element === null && was?.contains(document.activeElement))
        returnFocusRef.current?.()?.focus({ preventScroll: true });
      elementRef.current = element;
      setRef(sheetRef, element);
    },
    [sheetRef],
  );
  const pinToggle = React.useCallback(() => {
    const { selection, pinned, list, pinReach } = useGraphStore.getState();
    if (selection === null) return;
    setStage(togglePin({ selection, pinned, list }, pinReach(selection)));
  }, [setStage]);

  const [detail, setDetail] = React.useState<NodeDetail | null>(null);
  /** The selection `detail` was read for. */
  const [detailFor, setDetailFor] = React.useState<NodeId | null>(null);
  const [status, setStatus] = React.useState<"loading" | "ready" | "error">(
    "loading",
  );
  const [error, setError] = React.useState<string | null>(null);

  React.useEffect(() => {
    if (selection === null) return;
    // scope===null (pre-bootstrap) w/ a selection is structurally unreachable
    // today (selection only set post-bootstrap by GraphCanvas.clickNode) —
    // still fail-loud instead of leaving `status` stuck at "loading" if that
    // ever changes.
    if (scope === null) {
      setStatus("error");
      setError("No graph scope — cannot fetch node detail.");
      return;
    }
    const api = client ?? createHyllaClient();
    const ac = new AbortController();
    setStatus("loading");
    setError(null);
    api
      .nodeDetail(scope, selection)
      .then((d) => {
        if (ac.signal.aborted) return;
        setDetail(d);
        setDetailFor(selection);
        setStatus("ready");
      })
      .catch((err: unknown) => {
        if (ac.signal.aborted) return;
        setError(describeError(err));
        setStatus("error");
      });
    return () => ac.abort();
  }, [selection, scope, client]);
  // The graph's own name for the selection, so the title is the selected
  // node's from the first frame, before its detail arrives.
  const view = useGraphStore((s) => s.view);
  const listedName = React.useMemo(
    () =>
      selection === null
        ? undefined
        : view?.nodes.find((node) => node.id === selection)?.name,
    [view, selection],
  );

  const openSource = useOpenNodeSource(client);
  const head = useGraphStore((s) => s.head);
  /** What the last open of a node's source said: it holds for that node, in
   * that scope, at that head, so a new ingest lets the person try again. */
  const [sourceNote, setSourceNote] = React.useState<{
    for: NodeId;
    via: typeof openSource;
    at: typeof head;
    words: string;
    refused: boolean;
  } | null>(null);
  const openSourceOf = React.useCallback(() => {
    if (openSource === null || selection === null) return;
    const asked = selection;
    const at = head;
    // A new try drops the last one's note, so a later open that works shows
    // no old error.
    setSourceNote(null);
    openSource(asked).then(
      (reason) => {
        if (reason !== null)
          setSourceNote({
            for: asked,
            via: openSource,
            at,
            words: NO_SOURCE_WORDS[reason],
            refused: true,
          });
      },
      (err: unknown) =>
        setSourceNote({
          for: asked,
          via: openSource,
          at,
          words: `Can't open the source: ${describeError(err)}`,
          refused: false,
        }),
    );
  }, [openSource, selection, head]);

  if (!detailPanelShown(selection)) return null;
  const note =
    sourceNote !== null &&
    sourceNote.for === selection &&
    sourceNote.via === openSource &&
    sourceNote.at === head
      ? sourceNote
      : null;
  const pinRefused = !flow && !pinned && pinReach(selection) === "filtered";

  // A box opened from the bar lies over the sheet, as the thing just asked
  // for.
  // The phone's sheet has a set height, so its body's floor (60% of it) holds.
  const place = !layout.sheet
    ? "inset-y-0 right-0 z-30 w-80 border-l"
    : pinned
      ? "inset-x-0 top-1/2 bottom-0 z-30 border-t shadow-xl"
      : touch
        ? "inset-x-0 bottom-0 z-30 h-[45%] max-h-[45%] border-t shadow-xl"
        : "inset-x-0 bottom-0 z-30 max-h-[45%] border-t shadow-xl";

  const controlClass = `${touchClass(touch)} rounded-sm px-2 py-1 text-label hover:bg-accent focus-visible:outline focus-visible:outline-2 focus-visible:outline-ring`;
  const closeButton = (
    <button
      type="button"
      onClick={() => select(null)}
      aria-label="Close node detail"
      className={`${controlClass} shrink-0`}
    >
      Close
    </button>
  );
  const pinButton = !flow && (
    <button
      type="button"
      onClick={pinToggle}
      disabled={pinRefused}
      aria-keyshortcuts="P"
      className={`${controlClass} shrink-0 disabled:opacity-60`}
      data-testid="node-detail-pin"
    >
      {pinned ? "Unpin" : "Pin"}
      <KeyHint>P</KeyHint>
    </button>
  );
  const foldButton = !flow && layout.sheet && (
    <button
      type="button"
      onClick={selectedFold.toggle}
      disabled={!selectedFold.canFold}
      aria-pressed={selectedFold.isFolded}
      aria-label={selectedFoldLabel(selectedFold.isFolded)}
      aria-keyshortcuts="F"
      className={`${controlClass} disabled:opacity-60`}
      data-testid="node-detail-fold-selected"
    >
      {selectedFoldLabel(selectedFold.isFolded)}
      <KeyHint>F</KeyHint>
    </button>
  );
  // Only the detail read for this selection: the last node's never shows.
  const shown = status === "ready" && detailFor === selection ? detail : null;
  // The phone has no checkout to open a file from, so it offers no source; a
  // node that is part of no file has none to open.
  const sourceButton = openSource !== null &&
    !isPhoneBuild() &&
    shown?.node.core.locator !== null && (
      <Button
        type="button"
        variant="outline"
        size={touch ? "touch" : "sm"}
        onClick={openSourceOf}
        disabled={note?.refused === true}
        aria-label="Open source in the editor"
        className={touchClass(touch)}
        data-testid="node-detail-open-source"
      >
        Open source
      </Button>
    );
  // Offered only for the node shown, so a stale offer never goes elsewhere.
  // It goes away once the flow is in the node, so focus goes to the flow, as
  // after a double click.
  const goInButton = flow && goIn !== null && goIn.id === selection && (
    <Button
      type="button"
      variant="outline"
      size={touch ? "touch" : "sm"}
      onClick={() => {
        goIn.run();
        returnFocusRef.current?.()?.focus({ preventScroll: true });
      }}
      className={touchClass(touch)}
      data-testid="node-detail-go-in"
    >
      Go in
    </Button>
  );
  const notes = (
    <>
      {pinned && (
        <p
          className="text-small text-muted-foreground"
          data-testid="node-detail-pinned"
        >
          Pinned: the graph shows only this chain. Esc or Unpin shows the rest.
        </p>
      )}
      {pinRefused && (
        <p
          className="text-small text-muted-foreground"
          data-testid="node-detail-pin-refused"
        >
          Can't pin: this node is filtered out of the graph, so it has no chain
          to show.
        </p>
      )}
      {sourceButton && note !== null && (
        <p
          role="status"
          className="text-small text-muted-foreground"
          data-testid="node-detail-no-source"
        >
          {note.words}
        </p>
      )}
    </>
  );
  const title = nodeTitle(shown?.node.core.name || listedName, selection);

  return (
    <section
      ref={panelRef}
      aria-label="Node detail"
      data-testid="node-detail-panel"
      data-pinned={pinned}
      data-sheet={layout.sheet}
      className={`absolute flex flex-col bg-popover text-body ${place}`}
    >
      {/* The header stays put while the detail under it scrolls: the title,
          Close and Pin are always in view. On the phone it is compact, so the
          body keeps most of the sheet: the name (two lines at most; the whole
          name is in the body), then the kind, Pin and Close on one row. */}
      {touch ? (
        <div
          className="flex shrink-0 flex-col gap-1 px-4 pt-3 pb-2"
          data-testid="node-detail-header"
        >
          <h2
            data-panel-title=""
            className="line-clamp-2 break-words text-panel"
            data-testid="node-detail-title"
          >
            {title}
          </h2>
          <div className="flex items-center gap-2">
            <span
              className="min-w-0 flex-1 break-words text-small text-muted-foreground"
              data-testid="node-detail-header-kind"
            >
              {shown ? shortKind(shown.node.core.kind) : ""}
            </span>
            {pinButton}
            {goInButton}
            {sourceButton}
            {closeButton}
          </div>
        </div>
      ) : (
        <div
          className="flex shrink-0 flex-col gap-3 px-4 pt-4 pb-2"
          data-testid="node-detail-header"
        >
          <div className="flex items-center justify-between gap-2">
            {/* A sheet is titled by its node, as on the phone; the box at the
                right edge keeps its fixed title. The panel's label says what
                the box is either way. */}
            <h2
              data-panel-title=""
              className={
                layout.sheet
                  ? "line-clamp-2 min-w-0 break-words text-panel"
                  : "text-panel"
              }
              data-testid={layout.sheet ? "node-detail-title" : undefined}
            >
              {layout.sheet ? title : "Node detail"}
            </h2>
            {closeButton}
          </div>
          {notes}
          <div className="flex flex-wrap gap-2">
            {pinButton}
            {foldButton}
            {goInButton}
            {sourceButton}
          </div>
        </div>
      )}
      <div
        className={`flex flex-1 flex-col gap-3 overflow-y-auto px-4 pb-4 ${
          touch ? "min-h-[60%]" : "min-h-0"
        }`}
        data-testid="node-detail-body"
      >
        {touch && (
          <>
            {notes}
            {foldButton && (
              <div className="flex flex-wrap gap-2">{foldButton}</div>
            )}
          </>
        )}
        {list !== null && (
          <StepListBox
            list={list}
            touch={touch}
            onChoose={(index) => {
              const { selection, pinned, list } = useGraphStore.getState();
              setStage(chooseFromList({ selection, pinned, list }, index));
            }}
          />
        )}

        {status === "loading" && (
          <div
            role="status"
            aria-label="Loading node detail"
            className="flex justify-center p-4"
          >
            <Spinner className="size-5" />
          </div>
        )}

        {status === "error" && (
          <Alert variant="destructive" data-tone="error" className="mt-1">
            <AlertTitle>Node unavailable</AlertTitle>
            <AlertDescription>
              {error ?? "Failed to load node detail."}
            </AlertDescription>
          </Alert>
        )}

        {shown && (
          <>
            <div>
              <p className="text-small text-muted-foreground">id</p>
              <p
                className="break-all font-mono text-body"
                data-testid="node-detail-id"
              >
                {shown.node.core.id}
              </p>
            </div>
            <div>
              <p className="text-small text-muted-foreground">kind</p>
              <p data-testid="node-detail-kind">{shown.node.core.kind}</p>
            </div>
            <div>
              <p className="text-small text-muted-foreground">name</p>
              <p>{shown.node.core.name}</p>
            </div>
            <div>
              <p className="text-small text-muted-foreground">summary</p>
              <p data-testid="node-detail-summary-state">
                {shown.node.enrichment?.summary
                  ? shown.node.enrichment.summary
                  : shown.node.core.structural_only
                    ? "Structure only: no summary, no embedding"
                    : "not yet enriched"}
              </p>
            </div>
            <div>
              <h3 className="mb-1 text-section text-muted-foreground">
                Incoming ({shown.incoming.length})
              </h3>
              <ul data-testid="node-detail-incoming">
                {shown.incoming.map((e) => (
                  <EdgeRow
                    touch={touch}
                    key={`in:${e.from}->${e.to}:${e.edge_family}:${e.relation_kind ?? ""}`}
                    edge={e}
                    self={shown.node.core.id}
                    onSelect={select}
                  />
                ))}
              </ul>
            </div>
            <div>
              <h3 className="mb-1 text-section text-muted-foreground">
                Outgoing ({shown.outgoing.length})
              </h3>
              <ul data-testid="node-detail-outgoing">
                {shown.outgoing.map((e) => (
                  <EdgeRow
                    touch={touch}
                    key={`out:${e.from}->${e.to}:${e.edge_family}:${e.relation_kind ?? ""}`}
                    edge={e}
                    self={shown.node.core.id}
                    onSelect={select}
                  />
                ))}
              </ul>
            </div>
          </>
        )}
      </div>
    </section>
  );
}
