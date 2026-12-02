/**
 * A flow, drawn: a graph read through {@link useFlowRead}, laid out on the
 * layout worker and drawn by the flow surface. Nodes are boxes and ties are
 * edges. Every state, and what the read left out, is said in words; the
 * `words` prop holds the nouns and the lines that name what the graph is of.
 *
 * Clicks and keys pick nodes by {@link flowPickStep}: a click selects a node
 * and lights its chain, a second click pins it, an arrow key steps to the
 * next node, Enter or a double click goes in by `onOpen`. The surface's key shows the selected node's whole title.
 * A caller that keeps a selection of its own is told each change by
 * `onSelect`, and passes it back as `selected`; the pin stays the pane's.
 *
 * The header holds the caller's own choices, then the direction choice; a new
 * direction lays the same graph out again and keeps what is picked. A newer graph keeps the last drawing on
 * screen until its own layout is done, and keeps what is picked while the
 * graph still holds it; a selected node the newer graph lacks is let go, and
 * `onSelect` is told the node selected in its place, so a caller's selection
 * names a node on screen. A caller's selection the newer graph holds is
 * selected instead, and nothing is told. When a newer layout fails, the last drawing stays
 * and the count line says the failure. When a later read fails, the graph
 * read last stays drawn and a status line of its own says the failure.
 */

import {
  type ReactElement,
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { type FlowDirection, FlowDirectionChoice } from "./FlowDirectionChoice";
import { FlowSurface } from "./FlowSurface";
import { chainOf, flowAdjacency } from "./flowChain";
import type { FlowLayout } from "./flowIndex";
import {
  type FlowPick,
  type FlowPickEvent,
  flowPickStep,
  keepFlowPick,
  NO_PICK,
} from "./flowPick";
import { type FlowInput, type FlowNouns, shownWords } from "./fromBoard";
import { createLevelLayoutClient } from "./layout/levelLayoutClient";
import type { FlowState } from "./useBoardFlow";

/** The last layout done, and the graph it was for. */
interface Drawn {
  readonly input: FlowInput;
  readonly layout: FlowLayout;
}

/** Why the layout of a graph failed. */
interface LayoutFailure {
  readonly input: FlowInput;
  /** The error, as text; the pane's words go before it when it is shown. */
  readonly error: string;
}

/** What names the graph a pane draws. */
export interface FlowPaneWords extends FlowNouns {
  /** Said while a layout runs. */
  readonly layingOut: string;
  /** Starts the line that says a layout failed; the error follows it. */
  readonly layoutFailed: string;
}
/** Said after a layout failure while an older drawing stays on screen. */
export const DRAWING_KEPT_WORDS = "the last drawing stays shown.";
/** The name of the line that says a later read failed. */
export const FLOW_OLD = "Latest flow unavailable";

export function FlowPane({
  flow,
  words,
  label,
  direction,
  onDirectionChange,
  touch,
  onOpen,
  onSelect,
  selected,
  choices,
}: {
  readonly flow: FlowState;
  readonly words: FlowPaneWords;
  /** The surface's accessible name. */
  readonly label: string;
  readonly direction: FlowDirection;
  readonly onDirectionChange: (next: FlowDirection) => void;
  /** The direction choice's items are for a finger: 44 px at least. Left
   * out, only the phone build sizes them so. */
  readonly touch?: boolean;
  /** Goes in to a node, by its id: Enter on it, or a double click. */
  readonly onOpen: (id: string) => void;
  /** Told the node a click or a key selects, by its id, or null when the
   * selection is cleared. */
  readonly onSelect?: (id: string | null) => void;
  /** The caller's selection: the pane selects it while its graph holds it,
   * and tells nothing back. Left out, the selection is the pane's alone. */
  readonly selected?: string | null;
  /** The caller's own choices, shown in the header before the direction. */
  readonly choices?: ReactNode;
}): ReactElement {
  const [layouter] = useState(() => createLevelLayoutClient());
  useEffect(() => () => layouter.dispose(), [layouter]);
  const [drawn, setDrawn] = useState<Drawn | null>(null);
  const [failed, setFailed] = useState<LayoutFailure | null>(null);
  // The ref is what each event steps from: a double click's two events come
  // before React draws again.
  const pickRef = useRef<FlowPick>(NO_PICK);
  const [pick, setPickState] = useState<FlowPick>(NO_PICK);
  const setPick = useCallback((next: FlowPick) => {
    pickRef.current = next;
    setPickState(next);
  }, []);

  const input = flow.state === "ready" ? flow.input : null;
  // Read when a new graph comes, so a new selection alone keeps nothing again.
  const onSelectRef = useRef(onSelect);
  onSelectRef.current = onSelect;
  const selectedRef = useRef(selected);
  selectedRef.current = selected;
  useEffect(() => {
    if (input === null) return;
    const ids = new Set(input.nodes.map((node) => node.id));
    const was = pickRef.current.selected;
    const kept = keepFlowPick(
      pickRef.current,
      (id) => ids.has(id),
      input.focus,
    );
    setPick(kept);
    // A caller whose selection the new graph holds is told nothing: the
    // effect below selects it, so a node picked outside the pane wins over
    // the pane's pin.
    const theirs = selectedRef.current;
    if (theirs != null && ids.has(theirs)) return;
    if (was !== null && !ids.has(was) && kept.selected !== theirs)
      onSelectRef.current?.(kept.selected);
  }, [input, setPick]);
  // After the pick kept above, so a new graph takes the caller's selection.
  useEffect(() => {
    if (selected === undefined || input === null) return;
    const was = pickRef.current;
    if (was.selected === selected) return;
    if (selected !== null && !input.nodes.some((node) => node.id === selected))
      return;
    setPick({ selected, pinned: was.pinned, undo: null });
  }, [selected, input, setPick]);
  useEffect(() => {
    if (input === null) return;
    let current = true;
    layouter
      .layout(input.graph, { direction }, { keep: true })
      .then(({ result }) => {
        if (!current) return;
        setDrawn({ input, layout: result });
        setFailed(null);
      })
      .catch((error: unknown) => {
        if (
          !current ||
          (error instanceof DOMException && error.name === "AbortError")
        )
          return;
        setFailed({ input, error: String(error) });
      });
    return () => {
      current = false;
    };
  }, [input, layouter, direction]);

  const drawnInput = drawn?.input ?? null;
  const links = useMemo(() => {
    if (drawnInput === null) return null;
    const graph = {
      nodes: drawnInput.nodes,
      edges: drawnInput.edges,
      upper: drawnInput.graph.upper,
      lower: drawnInput.graph.lower,
    };
    const at = new Map(drawnInput.nodes.map((node, i) => [node.id, i]));
    return { graph, at, ...flowAdjacency(graph) };
  }, [drawnInput]);
  const focus = pick.pinned ?? pick.selected;
  const chain = useMemo(() => {
    const start = focus === null ? undefined : links?.at.get(focus);
    return links === null || start === undefined
      ? null
      : chainOf(links.graph, links.down, links.up, start);
  }, [links, focus]);
  const act = (event: FlowPickEvent) => {
    const was = pickRef.current.selected;
    const step = flowPickStep(pickRef.current, event);
    setPick(step.pick);
    if (step.pick.selected !== was) onSelect?.(step.pick.selected);
    if (step.open !== null) onOpen(step.open);
  };
  // The failure line is built here, so new words for it lay nothing out again.
  const status =
    flow.state !== "ready"
      ? flow.words
      : failed !== null && failed.input === flow.input
        ? drawn === null
          ? `${words.layoutFailed}: ${failed.error}`
          : `${words.layoutFailed}: ${failed.error} — ${DRAWING_KEPT_WORDS}`
        : drawn === null || drawn.input !== flow.input
          ? words.layingOut
          : [...shownWords(drawn.input, words), ...flow.leftOut].join(" ");

  return (
    <div className="flex min-h-0 flex-1 flex-col" data-flow-pane="">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 px-4 py-2">
        <p
          className="min-w-0 flex-1 text-body text-muted-foreground"
          role="status"
          data-testid="flow-status"
        >
          {status}
        </p>
        {choices}
        <FlowDirectionChoice
          value={direction}
          onChange={onDirectionChange}
          touch={touch}
        />
      </div>
      {flow.state === "ready" && flow.note !== undefined && (
        <p
          className="px-4 pb-2 text-body text-muted-foreground"
          role="status"
          data-testid="flow-note"
        >
          {flow.note}
        </p>
      )}
      {flow.state === "ready" && flow.error !== null && (
        <p
          className="px-4 pb-2 text-body text-destructive"
          role="status"
          aria-label={FLOW_OLD}
          data-tone="error"
          data-testid="flow-read-error"
        >
          {flow.error}
        </p>
      )}
      {/* Sized by the pane, not by its drawing: the surface fills it whole. */}
      <div className="relative min-h-80 flex-1">
        {flow.state === "ready" && drawn !== null && (
          <div className="absolute inset-0">
            <FlowSurface
              layout={drawn.layout}
              boxWidth={drawn.input.width}
              boxHeight={drawn.input.height}
              nodes={drawn.input.nodes}
              edges={drawn.input.edges}
              edgeEnds={drawn.input.graph}
              lit={chain?.nodes ?? null}
              litEdges={chain?.edges ?? null}
              dimmed={chain !== null}
              selected={pick.selected}
              pinned={pick.pinned}
              label={label}
              onNodeClick={(id) =>
                act({ kind: "click", id, lit: chain?.nodes ?? null })
              }
              onNodeDoubleClick={(id) => act({ kind: "double", id })}
              onNodeEnter={(id) => act({ kind: "enter", id })}
              onNodePin={(id) => act({ kind: "pin", id })}
              onNodeStep={(id) => act({ kind: "step", id })}
              onUnpin={() => act({ kind: "unpin" })}
              onClearSelection={() => act({ kind: "escape" })}
              onBackgroundClick={() => act({ kind: "background" })}
            />
          </div>
        )}
      </div>
    </div>
  );
}
