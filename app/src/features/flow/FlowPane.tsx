/**
 * A flow, drawn: a graph read through {@link useFlowRead}, laid out on the
 * layout worker and drawn by the flow surface. Nodes are boxes and ties are
 * edges. Every state, and what the read left out, is said in words; the
 * `words` prop holds the nouns and the lines that name what the graph is of.
 *
 * Clicks and keys pick nodes by {@link flowPickStep}: a click selects a node
 * and lights its chain, a second click pins it, an arrow key steps to the
 * next node, Enter or a double click goes in by `onOpen`. The surface's key shows the selected node's whole title.
 * A pointer that rests on a box shows its hover box; with nothing selected
 * or pinned it lights that box's chain too, beside the pick and never in it.
 * A caller that keeps a selection of its own is told each change by
 * `onSelect`, and passes it back as `selected`; the pin stays the pane's.
 *
 * A pin draws only the pinned node's chain, found in the whole graph, and
 * the status says how many nodes that hides. A strip above the drawing,
 * outside its pan and zoom, names the pinned node and holds Unpin and a
 * button that brings the pinned box into view. While pinned, every box drawn
 * is on the chain, so a click selects and a second click pins that box, whose
 * own chain is then drawn. Until the chain is drawn, the whole graph is shown
 * as with no pin. A selection off the pinned chain, by a click or by the
 * caller, drops the pin, so a selected node is always drawn. A new pin or an
 * unpin brings the box that had the keys, else the selected one, into view
 * once its drawing is on screen, and gives it the keys when they were in the
 * pane at the pin and still are; going in brings nothing into view. Unpin
 * draws the last whole layout again, when it is still current, without a
 * new one; so does a pin back to one of the last few chains.
 *
 * A caller that opens a room beside the pane names it by `room`. When the
 * room opens or changes, and the selected box is drawn, the box is brought
 * whole into view by the smallest camera move, if any of it left the view;
 * the keys stay where they are. A room that closes, a resize with the room
 * as it was, or a pin's own box still to come moves nothing.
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

import { Button } from "@/components/ui/button";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import {
  type ReactElement,
  type ReactNode,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { type FlowDirection, FlowDirectionChoice } from "./FlowDirectionChoice";
import { FlowSurface, PIN_PATH } from "./FlowSurface";
import { chainOf } from "./flowChain";
import type { FlowLayout } from "./flowIndex";
import {
  type FlowPick,
  type FlowPickEvent,
  flowPickStep,
  keepFlowPick,
  NO_PICK,
} from "./flowPick";
import {
  chainNodes,
  type FlowLinks,
  flowLinks,
  type SubFlow,
  subFlowInput,
} from "./flowPinned";
import {
  type FlowInput,
  type FlowNouns,
  pinnedWords,
  shownWords,
} from "./fromBoard";
import { createLevelLayoutClient } from "./layout/levelLayoutClient";
import type { FlowState } from "./useBoardFlow";

/** The last layout done, and the graph it was for. */
interface Drawn {
  readonly input: FlowInput;
  readonly layout: FlowLayout;
  /** The drawing is of the pinned chain, cut from the graph. */
  readonly cut: boolean;
}

/** Why the layout of a graph failed. */
interface LayoutFailure {
  readonly input: FlowInput;
  /** The error, as text; the pane's words go before it when it is shown. */
  readonly error: string;
}

/** A box to bring into view once its drawing is on screen. */
interface Reveal {
  readonly id: string;
  readonly seq: number;
  readonly focus: boolean;
  /** The smallest move that shows it whole, not a centring. */
  readonly edge: boolean;
}

/** The input drawn: the whole graph, or the pinned chain cut from it. A
 * chain that holds every box is the whole graph, so it lays nothing out. */
function shownOf(
  input: FlowInput,
  links: FlowLinks,
  pinned: string | null,
): SubFlow {
  const keep = pinned === null ? null : chainNodes(links, pinned);
  return keep === null || keep.size === input.nodes.length
    ? { input, hidden: 0 }
    : subFlowInput(input, keep);
}

/** How many chains keep their drawn input and layout, past the one on screen. */
const KEPT_CHAINS = 3;

/** Whether two id sets hold the same ids. */
const sameIds = (p: ReadonlySet<string>, q: ReadonlySet<string>) =>
  p.size === q.size && [...p].every((id) => q.has(id));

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

/** A way in to the selected box from outside the drawing: `run` goes in to
 * `id` exactly as a double click on its box does. */
export interface GoIn {
  readonly id: string;
  readonly run: () => void;
}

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
  room = null,
  onGoInChange,
  stripAction,
}: {
  readonly flow: FlowState;
  readonly words: FlowPaneWords;
  /** The surface's accessible name. */
  readonly label: string;
  readonly direction: FlowDirection;
  readonly onDirectionChange: (next: FlowDirection) => void;
  /** The direction choice's items and the pin strip's buttons are for a
   * finger: 44 px at least. Left out, only the phone build sizes them so. */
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
  /** The room the caller gives a panel beside the pane, by a name of its
   * own, or null when it has none. */
  readonly room?: string | null;
  /** Told the way in to the selected box, or null when no box is selected
   * or the selected box is the one the flow is already in. */
  readonly onGoInChange?: (goIn: GoIn | null) => void;
  /** What the strip under a narrow drawing holds after the selected box's
   * title, for that box, by its id. */
  readonly stripAction?: (id: string) => ReactNode;
}): ReactElement {
  const [layouter] = useState(() => createLevelLayoutClient());
  useEffect(() => () => layouter.dispose(), [layouter]);
  const [drawn, setDrawn] = useState<Drawn | null>(null);
  const drawnRef = useRef(drawn);
  drawnRef.current = drawn;
  const [failed, setFailed] = useState<LayoutFailure | null>(null);
  const paneRef = useRef<HTMLDivElement>(null);
  // Whether the keys are in the pane. The page itself counts only when told:
  // a box the keys were on may have gone with the drawing it was in.
  const keysHere = useCallback((page: boolean) => {
    const active = document.activeElement;
    if (active === null || active === document.body) return page;
    return paneRef.current?.contains(active) === true;
  }, []);
  const linksRef = useRef<FlowLinks | null>(null);
  // The box to bring into view once the drawing a pin or an unpin asks for
  // is on screen: the first of these ids that drawing holds.
  const revealAfter = useRef<{
    ids: readonly string[];
    focus: boolean;
  } | null>(null);
  // A press outside the pane before the drawing comes takes the keys from
  // the box, also when they fall to the page, where `keysHere` counts them.
  useEffect(() => {
    const away = (event: PointerEvent) => {
      const want = revealAfter.current;
      if (want === null || !want.focus) return;
      const target = event.target;
      if (target instanceof Node && paneRef.current?.contains(target)) return;
      revealAfter.current = { ...want, focus: false };
    };
    document.addEventListener("pointerdown", away, true);
    return () => document.removeEventListener("pointerdown", away, true);
  }, []);
  const [reveal, setReveal] = useState<Reveal | null>(null);
  const revealRef = useRef(reveal);
  revealRef.current = reveal;
  // Counts every reveal asked for, so each has a seq of its own even after
  // the one before was let go.
  const revealSeq = useRef(0);
  const askReveal = useCallback((id: string, focus: boolean, edge = false) => {
    revealSeq.current += 1;
    setReveal({ id, focus, edge, seq: revealSeq.current });
  }, []);
  // The ref is what each event steps from: a double click's two events come
  // before React draws again.
  const pickRef = useRef<FlowPick>(NO_PICK);
  const [pick, setPickState] = useState<FlowPick>(NO_PICK);
  const setPick = useCallback(
    (asked: FlowPick, reveal = true) => {
      const was = pickRef.current;
      // Only the pinned chain is drawn: a selection off it drops the pin, so
      // what is selected is drawn.
      const links = linksRef.current;
      const next =
        asked.pinned !== null &&
        asked.selected !== null &&
        links !== null &&
        chainNodes(links, asked.pinned)?.has(asked.selected) === false
          ? { ...asked, pinned: null, undo: null }
          : asked;
      if (next.pinned !== was.pinned && !reveal) revealAfter.current = null;
      else if (next.pinned !== was.pinned) {
        // The keys stay with the pane, and with their box when it is drawn.
        const pane = paneRef.current;
        const active = document.activeElement;
        const at = active?.closest?.("[data-flow-node]");
        const keyed =
          at == null || pane === null || !pane.contains(at)
            ? undefined
            : drawnRef.current?.input.nodes[
                Number(at.getAttribute("data-flow-node"))
              ]?.id;
        revealAfter.current = {
          ids: [keyed, next.selected, next.pinned, was.pinned].filter(
            (id): id is string => id != null,
          ),
          focus: keysHere(false),
        };
      }
      pickRef.current = next;
      setPickState(next);
    },
    [keysHere],
  );

  const input = flow.state === "ready" ? flow.input : null;
  const links = useMemo(
    () => (input === null ? null : flowLinks(input)),
    [input],
  );
  linksRef.current = links;
  // The drawn input of each of the last few pins of this graph: a pin that
  // keeps the same boxes as one of them keeps its input, so it lays nothing
  // out again. A double click's first click may pin its box for a moment
  // before going in puts the old pin back.
  const shownMemo = useRef<{
    input: FlowInput;
    subs: readonly {
      keep: ReadonlySet<string> | null;
      sub: SubFlow;
    }[];
  } | null>(null);
  const shownSub = useMemo(() => {
    if (input === null || links === null) return null;
    const keep = pick.pinned === null ? null : chainNodes(links, pick.pinned);
    const subs =
      shownMemo.current?.input === input ? shownMemo.current.subs : [];
    const hit = subs.find(
      (s) =>
        s.keep === keep ||
        (s.keep !== null && keep !== null && sameIds(s.keep, keep)),
    );
    const sub = hit?.sub ?? shownOf(input, links, pick.pinned);
    shownMemo.current = {
      input,
      // The whole graph's and each chain's whose layout is kept.
      subs: [{ keep, sub }, ...subs.filter((s) => s !== hit)].slice(
        0,
        KEPT_CHAINS + 2,
      ),
    };
    return sub;
  }, [input, links, pick.pinned]);
  const shown = shownSub?.input ?? null;
  const shownRef = useRef(shown);
  shownRef.current = shown;
  // What is on screen decides, so the whole graph drawn while the chain lays
  // out, or after its layout failed, dims and pins as an unpinned one does.
  // A chain that holds every box is drawn as the whole graph, and is the
  // pinned chain once pinned.
  const filtered =
    drawn?.cut === true ||
    (pick.pinned !== null &&
      shown === input &&
      drawn?.input === input &&
      shownSub?.hidden === 0);
  // Read when a new graph comes, so a new selection alone keeps nothing again.
  const onSelectRef = useRef(onSelect);
  onSelectRef.current = onSelect;
  const selectedRef = useRef(selected);
  selectedRef.current = selected;
  useEffect(() => {
    if (input === null || links === null) return;
    const ids = links.at;
    const was = pickRef.current.selected;
    let kept = keepFlowPick(pickRef.current, (id) => ids.has(id), input.focus);
    // Only the pinned chain is drawn: a selection off it goes back to the pin.
    const pinned = kept.pinned;
    if (
      pinned !== null &&
      kept.selected !== null &&
      chainNodes(links, pinned)?.has(kept.selected) !== true
    )
      kept = { selected: pinned, pinned, undo: null };
    setPick(kept);
    // A caller whose selection the new graph holds is told nothing: the
    // effect below selects it, so a node picked outside the pane wins over
    // the pane's pin.
    const theirs = selectedRef.current;
    if (theirs != null && ids.has(theirs)) return;
    if (was !== null && kept.selected !== was && kept.selected !== theirs)
      onSelectRef.current?.(kept.selected);
  }, [input, links, setPick]);
  // After the pick kept above, so a new graph takes the caller's selection.
  // One off the pinned chain drops the pin, so what is selected is drawn.
  useEffect(() => {
    if (selected === undefined || links === null) return;
    const was = pickRef.current;
    if (was.selected === selected) return;
    if (selected !== null && !links.at.has(selected)) return;
    const onChain =
      was.pinned === null ||
      selected === null ||
      chainNodes(links, was.pinned)?.has(selected) === true;
    setPick({ selected, pinned: onChain ? was.pinned : null, undo: null });
  }, [selected, links, setPick]);
  // The layouts done for this graph and direction: the whole graph's, so an
  // unpin draws it again at once, and the last few chains', so a pin back to
  // one draws it again with no new layout and leaves the camera where it is.
  const laid = useRef<{
    input: FlowInput;
    direction: FlowDirection;
    whole: Drawn | null;
    chains: readonly Drawn[];
  } | null>(null);
  useEffect(() => {
    if (shown === null || input === null) return;
    if (laid.current?.input !== input || laid.current.direction !== direction)
      laid.current = { input, direction, whole: null, chains: [] };
    const cache = laid.current;
    const done =
      shown === input
        ? cache.whole
        : cache.chains.find((d) => d.input === shown);
    if (done != null) {
      setDrawn(done);
      setFailed(null);
      return;
    }
    let current = true;
    layouter
      .layout(shown.graph, { direction }, { keep: true })
      .then(({ result }) => {
        if (!current) return;
        const next = { input: shown, layout: result, cut: shown !== input };
        if (shown === input) cache.whole = next;
        else cache.chains = [next, ...cache.chains].slice(0, KEPT_CHAINS + 1);
        setDrawn(next);
        setFailed(null);
      })
      .catch((error: unknown) => {
        if (
          !current ||
          (error instanceof DOMException && error.name === "AbortError")
        )
          return;
        // The box asked for waits on no later drawing: it may come while the
        // person works elsewhere.
        revealAfter.current = null;
        setFailed({ input: shown, error: String(error) });
      });
    return () => {
      current = false;
    };
  }, [shown, input, layouter, direction]);
  // A pin's or an unpin's box comes into view once its drawing is on screen.
  // biome-ignore lint/correctness/useExhaustiveDependencies: each new pick may have left a box to bring into view.
  useEffect(() => {
    const want = revealAfter.current;
    if (want === null || drawn === null || drawn.input !== shown) return;
    revealAfter.current = null;
    const id = want.ids.find((at) =>
      drawn.input.nodes.some((node) => node.id === at),
    );
    // The keys may have gone elsewhere while the drawing was laid out.
    if (id !== undefined) askReveal(id, want.focus && keysHere(true));
  }, [drawn, shown, pick, askReveal, keysHere]);

  // A room opened or changed beside the pane keeps the selected box in view,
  // before the frame is painted. The caller's selection is read, as the pick
  // takes it only after this.
  const roomWas = useRef(room);
  useLayoutEffect(() => {
    const was = roomWas.current;
    roomWas.current = room;
    if (room === null || room === was) return;
    const id =
      selectedRef.current === undefined
        ? pickRef.current.selected
        : selectedRef.current;
    const on = drawnRef.current;
    if (id === null || on === null || on.input !== shownRef.current) return;
    if (!on.input.nodes.some((node) => node.id === id)) return;
    // A pin's or an unpin's own box comes into view on its own; a reveal
    // that waits for a box this drawing lacks gives way.
    const waiting = revealRef.current;
    if (
      revealAfter.current !== null ||
      (waiting !== null &&
        on.input.nodes.some((node) => node.id === waiting.id))
    )
      return;
    askReveal(id, false, true);
  }, [room, askReveal]);

  const drawnInput = drawn?.input ?? null;
  const drawnLinks = useMemo(
    () => (drawnInput === null ? null : flowLinks(drawnInput)),
    [drawnInput],
  );
  // The box the hover box shows: it lights its chain only while nothing is
  // picked, so a selection or a pin never changes under the pointer.
  const [hovered, setHovered] = useState<string | null>(null);
  const focus = pick.pinned ?? pick.selected ?? hovered;
  const chain = useMemo(() => {
    const start = focus === null ? undefined : drawnLinks?.at.get(focus);
    return drawnLinks === null || start === undefined
      ? null
      : chainOf(drawnLinks.graph, drawnLinks.down, drawnLinks.up, start);
  }, [drawnLinks, focus]);
  const pinnedAt =
    pick.pinned === null ? undefined : links?.at.get(pick.pinned);
  const pinnedTitle =
    pinnedAt === undefined ? null : (input?.nodes[pinnedAt]?.title ?? null);
  const touchSize = touch ?? isPhoneBuild();
  const act = (event: FlowPickEvent) => {
    const was = pickRef.current.selected;
    const step = flowPickStep(pickRef.current, event);
    // Going in hands the keys to what opens: no box is brought into view.
    setPick(step.pick, step.open === null);
    if (step.pick.selected !== was) onSelect?.(step.pick.selected);
    if (step.open !== null) onOpen(step.open);
  };
  // A way in from outside is the double click itself, so the two never part.
  const actRef = useRef(act);
  actRef.current = act;
  const goInId =
    input !== null &&
    links !== null &&
    pick.selected !== null &&
    pick.selected !== input.focus &&
    links.at.has(pick.selected)
      ? pick.selected
      : null;
  useEffect(() => {
    if (onGoInChange === undefined) return;
    onGoInChange(
      goInId === null
        ? null
        : {
            id: goInId,
            run: () => actRef.current({ kind: "double", id: goInId }),
          },
    );
    return () => onGoInChange(null);
  }, [goInId, onGoInChange]);
  // The failure line is built here, so new words for it lay nothing out again.
  const status =
    flow.state !== "ready"
      ? flow.words
      : failed !== null && failed.input === shown
        ? drawn === null
          ? `${words.layoutFailed}: ${failed.error}`
          : `${words.layoutFailed}: ${failed.error} — ${DRAWING_KEPT_WORDS}`
        : drawn === null || drawn.input !== shown
          ? words.layingOut
          : [
              ...shownWords(drawn.input, words),
              ...(filtered && shownSub !== null
                ? [pinnedWords(shownSub.hidden, words)]
                : []),
              ...flow.leftOut,
            ].join(" ");

  return (
    <div
      ref={paneRef}
      className="flex min-h-0 flex-1 flex-col"
      data-flow-pane=""
    >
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
      {pick.pinned !== null && pinnedTitle !== null && (
        // Outside the drawing's pan and zoom, so it stays put while they move.
        <div
          className="flex flex-wrap items-center gap-x-3 gap-y-1 border-border border-t px-4 py-2"
          data-flow-pinned=""
        >
          <svg
            className="size-4 shrink-0 fill-primary"
            aria-hidden="true"
            viewBox="0 0 16 16"
          >
            <path d={PIN_PATH} />
          </svg>
          <p className="min-w-0 flex-1 text-body break-words">
            Pinned: {pinnedTitle}
          </p>
          <Button
            type="button"
            variant="outline"
            size={touchSize ? "touch" : "sm"}
            className="motion-reduce:transition-none"
            aria-label={`Show pinned box ${pinnedTitle}`}
            onClick={() => {
              const id = pickRef.current.pinned;
              if (id !== null) askReveal(id, true);
            }}
          >
            Show pinned box
          </Button>
          <Button
            type="button"
            variant="outline"
            size={touchSize ? "touch" : "sm"}
            className="motion-reduce:transition-none"
            aria-label={`Unpin ${pinnedTitle}`}
            onClick={(e) => {
              // The button goes with the strip: the surface holds the keys
              // until the box it brings into view takes them.
              const surface =
                paneRef.current?.querySelector<HTMLElement>(".flow-surface");
              if (surface && e.currentTarget === document.activeElement)
                surface.focus({ preventScroll: true });
              act({ kind: "unpin" });
            }}
          >
            Unpin
          </Button>
        </div>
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
              // Every box drawn while pinned is on the chain: none is dimmed,
              // and a click selects rather than taking the pin at once.
              dimmed={chain !== null && !filtered}
              selected={pick.selected}
              pinned={pick.pinned}
              label={label}
              reveal={reveal}
              onRevealed={(seq) =>
                setReveal((r) => (r?.seq === seq ? null : r))
              }
              pinShowsChain
              pinNamed
              onNodeClick={(id) =>
                act({
                  kind: "click",
                  id,
                  lit: filtered ? null : (chain?.nodes ?? null),
                })
              }
              onNodeDoubleClick={(id) => act({ kind: "double", id })}
              onNodeEnter={(id) => act({ kind: "enter", id })}
              onNodePin={(id) => act({ kind: "pin", id })}
              onNodeStep={(id) => act({ kind: "step", id })}
              onUnpin={() => act({ kind: "unpin" })}
              onClearSelection={() => act({ kind: "escape" })}
              onBackgroundClick={() => act({ kind: "background" })}
              onNodeHover={setHovered}
              onHoverEnd={() => setHovered(null)}
              stripAction={stripAction}
            />
          </div>
        )}
      </div>
    </div>
  );
}
