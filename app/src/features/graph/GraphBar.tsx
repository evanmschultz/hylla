/**
 * The graph's frame, by band (`graphLayout.ts`).
 *
 * - The bar, in the narrow and phone bands: the search field, the kind filter
 *   and one button per box. A button opens its box under the bar and closes it
 *   again; Escape and a click outside close it too, and only one box is open
 *   at a time. Nothing floats over the canvas until a person asks. The narrow
 *   band puts it all in one row; the phone puts the search field alone in the
 *   first row and the rest in the second. Under them, one line of its own says
 *   why a muted button does nothing, while one does.
 * - The docked column, in the wide band: every box stacked at the left, with
 *   its own scroll, and the search row at the top of the canvas area beside it.
 *
 * The canvas area keeps one place in the tree in every band, so a band change
 * never remounts the graph.
 */

import { Button } from "@/components/ui/button";
import {
  Activity01Icon,
  FileImportIcon,
  Folder01Icon,
  Idea01Icon,
  PaintBoardIcon,
} from "@hugeicons/core-free-icons";
import type { IconSvgElement } from "@hugeicons/react";
import { HugeiconsIcon } from "@hugeicons/react";
import * as React from "react";
import {
  BAR_BOXES,
  type BarBox,
  type BoxState,
  barBoxClass,
  barBoxId,
  boxState,
  boxWithFocus,
  createGraphHosts,
  dockBoxClass,
  focusIn,
  GraphBarProvider,
  type GraphBarState,
  GraphHostsProvider,
  type GraphLayout,
  GraphLayoutProvider,
  giveFocusBack,
  graphFills,
  graphState,
  type HeldFocus,
  HostSlot,
  useGraphBar,
} from "./graphLayout";
import { isComposingKey } from "./stage";

const NAMES: Readonly<
  Record<BarBox, { readonly name: string; readonly icon: IconSvgElement }>
> = {
  artifacts: { name: "Artifacts", icon: Folder01Icon },
  concepts: { name: "Concepts", icon: Idea01Icon },
  status: { name: "Graph status", icon: Activity01Icon },
  legend: { name: "Colour legend", icon: PaintBoardIcon },
  ingest: { name: "Ingest a repository", icon: FileImportIcon },
};

/** Why a box the graph fills does not open while there is no graph. */
export const NOT_DRAWN = "Nothing to show until the graph is drawn.";

/** The place of {@link NOT_DRAWN} in the bar: a row of its own, one line
 * high, there in every state, so the bar keeps one height as the graph comes
 * and goes. */
export const NOT_DRAWN_CLASS =
  "h-5 basis-full truncate text-small leading-5 text-muted-foreground";

/** What a box the graph fills shows while the graph is being rebuilt. */
export const UPDATING = "Updating…";

/** How long the frame's spoken line stays, so the same words said again are
 * read again. */
export const SAID_MS = 3000;

/** Marks a bar button, so a click on one is not a click outside its box. */
const TRIGGER = "data-graph-bar-trigger";

/** Marks a box's own element, so a click in its padding is inside it. */
const BOX = "data-graph-box";

/** The bar's button for `box`, while the bar is drawn. */
function triggerOf(box: BarBox): HTMLElement | null {
  return document.querySelector<HTMLElement>(`[${TRIGGER}="${box}"]`);
}

/** Whether `element` is in sight and can take focus: nothing over it is
 * hidden or inert, and it is not muted. */
function canTakeFocus(element: HTMLElement): boolean {
  if (element.closest("[hidden], .hidden, [inert]") !== null) return false;
  return !(element as HTMLButtonElement).disabled;
}

/** What can take focus from the keyboard. */
const FOCUSABLE =
  'a[href], button, input, select, textarea, [tabindex]:not([tabindex="-1"])';

/** The first element in `host` that is in sight and can take focus. */
function firstFocusableIn(host: HTMLElement): HTMLElement | null {
  return (
    Array.from(host.querySelectorAll<HTMLElement>(FOCUSABLE)).find(
      canTakeFocus,
    ) ?? null
  );
}

/**
 * The element in `host` that stands where `was` stood before the graph was
 * rebuilt: `was` itself while still there, else the one with its id, its
 * node id or its slug, in that order, the one in sight first where several
 * share it; else the one element with its test id, when only one has it;
 * else null. A test id shared by every row names no row, and a guess could
 * put focus on a different control.
 */
export function sameElementIn(
  host: HTMLElement,
  was: HTMLElement,
): HTMLElement | null {
  if (was.isConnected && host.contains(was)) return was;
  const withSame = (name: string): HTMLElement[] => {
    const value = was.getAttribute(name);
    if (value === null || value === "") return [];
    return Array.from(host.querySelectorAll<HTMLElement>(`[${name}]`)).filter(
      (element) => element.getAttribute(name) === value,
    );
  };
  for (const name of ["id", "data-node-id", "data-slug"]) {
    const found = withSame(name);
    if (found.length > 0) return found.find(canTakeFocus) ?? found[0];
  }
  const byTestId = withSame("data-testid");
  return byTestId.length === 1 ? byTestId[0] : null;
}

/** The name the bar's button for `box` reads: a running ingest says so. */
export function barButtonName(box: BarBox, ingestRun: string | null): string {
  const { name } = NAMES[box];
  return box === "ingest" && ingestRun !== null
    ? `${name}: ${ingestRun}`
    : name;
}

/**
 * Closes the open box on Escape, before the graph's own keys see it, and on
 * a press outside the box and the bar's buttons. Escape gives focus back to
 * the box's button; a press outside leaves focus where the press put it.
 */
export function useBarDismiss(): void {
  const { open, setOpen, closeBox } = useGraphBar();
  React.useEffect(() => {
    if (open === null) return;
    const box = (): Element | null =>
      document.querySelector(`[${BOX}="${open}"]`);
    const onKey = (event: KeyboardEvent): void => {
      if (event.key !== "Escape" || isComposingKey(event)) return;
      event.preventDefault();
      event.stopPropagation();
      closeBox();
    };
    const onPress = (event: PointerEvent): void => {
      const target = event.target;
      if (!(target instanceof Element)) return;
      if (box()?.contains(target)) return;
      if (target.closest(`[${TRIGGER}]`) !== null) return;
      setOpen(null);
    };
    window.addEventListener("keydown", onKey, { capture: true });
    document.addEventListener("pointerdown", onPress, { capture: true });
    return () => {
      window.removeEventListener("keydown", onKey, { capture: true });
      document.removeEventListener("pointerdown", onPress, { capture: true });
    };
  }, [open, setOpen, closeBox]);
}

/** Closes the bar's open box on Escape or a press outside it. */
function BarDismiss(): null {
  useBarDismiss();
  return null;
}

/**
 * The bar. One flex row that wraps: on the phone (`rows` 2) the search field
 * takes the whole first row. The same elements serve both, so a change
 * between them moves nothing. The reason line takes the last row in every
 * state, so the bar keeps its height as the graph comes and goes.
 */
export function GraphBar({ rows }: { rows: 1 | 2 }): React.ReactElement {
  const { open, setOpen, ingestRun, graph } = useGraphBar();
  const two = rows === 2;
  const notDrawnId = React.useId();
  return (
    <div
      className="relative z-40 flex shrink-0 flex-wrap items-center gap-1 border-b border-border bg-background px-2 py-1"
      data-testid="graph-bar"
      data-rows={rows}
    >
      <HostSlot
        part="search"
        className={two ? "flex min-w-0 basis-full" : "flex min-w-0 flex-1"}
        data-testid="graph-bar-search"
      />
      <HostSlot
        part="kind"
        className={two ? "flex min-w-0 flex-1" : "flex w-28 shrink-0"}
      />
      <div role="toolbar" aria-label="Graph boxes" className="flex gap-1">
        {BAR_BOXES.map((box) => {
          const name = barButtonName(box, ingestRun);
          const running = box === "ingest" && ingestRun !== null;
          // A box the graph fills has nothing with no graph: its button
          // stays in reach, muted, and says why instead of opening. While the
          // graph is rebuilt the box opens and says so.
          const ready = boxState(box, graph) !== "absent";
          return (
            <Button
              key={box}
              type="button"
              variant="ghost"
              size="icon"
              className="relative"
              aria-label={name}
              aria-expanded={ready && open === box}
              aria-controls={ready ? barBoxId(box) : undefined}
              aria-disabled={ready ? undefined : true}
              aria-describedby={ready ? undefined : notDrawnId}
              onClick={() => {
                if (ready) setOpen(open === box ? null : box);
              }}
              data-testid={`graph-bar-${box}`}
              {...{ [TRIGGER]: box }}
            >
              <HugeiconsIcon
                icon={NAMES[box].icon}
                strokeWidth={1.75}
                aria-hidden="true"
              />
              {running && (
                // A busy mark: a closed box still shows its run.
                <span
                  aria-hidden="true"
                  className="absolute top-1 right-1 size-2 animate-pulse rounded-full bg-primary motion-reduce:animate-none"
                  data-testid="graph-bar-ingest-running"
                />
              )}
            </Button>
          );
        })}
      </div>
      {/* Why the muted buttons do nothing yet: in sight, and read with each
        of them. */}
      <p
        id={notDrawnId}
        className={NOT_DRAWN_CLASS}
        data-testid="graph-bar-not-drawn"
      >
        {graph === "absent" ? NOT_DRAWN : ""}
      </p>
    </div>
  );
}

/**
 * The place of one box: its look, the box's host and, while the graph is
 * rebuilt, a line that says so. `live` makes that line a status a screen
 * reader reads: the box a person opened from the bar.
 */
function BoxPlace({
  box,
  state,
  className,
  live,
}: {
  box: BarBox;
  state: BoxState;
  className: string;
  live: boolean;
}): React.ReactElement {
  return (
    <div className={className} {...{ [BOX]: box }}>
      {state === "rebuilding" && (
        <p
          id={barBoxId(box)}
          role={live ? "status" : undefined}
          className="text-muted-foreground"
          data-testid="graph-box-updating"
          data-box={box}
        >
          {UPDATING}
        </p>
      )}
      <HostSlot part={box} className="contents" />
    </div>
  );
}

/**
 * The frame of a graph laid out as `layout`: the bar or the docked column,
 * and the canvas area, which holds `children`. `rootRef` takes the frame's
 * own element, the one its layout is measured from.
 */
export function GraphShell({
  layout,
  rootRef,
  children,
}: {
  layout: GraphLayout;
  rootRef?: React.Ref<HTMLDivElement>;
  children: React.ReactNode;
}): React.ReactElement {
  const [hosts] = React.useState(createGraphHosts);
  const [open, setOpenState] = React.useState<BarBox | null>(null);
  // Kept here, not in the concept box, so a rebuild that remounts the box
  // opens the same group again.
  const [openConcept, setOpenConcept] = React.useState<string | null>(null);
  const frameRef = React.useRef<HTMLDivElement | null>(null);
  const setFrame = React.useCallback(
    (element: HTMLDivElement | null) => {
      frameRef.current = element;
      if (typeof rootRef === "function") rootRef(element);
      else if (rootRef) rootRef.current = element;
    },
    [rootRef],
  );
  const [ingestRun, setIngestRun] = React.useState<string | null>(null);
  const [present, setPresent] = React.useState(false);
  const [canvasIn, setCanvasInState] = React.useState(false);
  /** Counts each mounting of the canvas, so a box filled again gives its
   * focus back. */
  const [drawings, setDrawings] = React.useState(0);
  const setCanvasIn = React.useCallback((next: boolean) => {
    setCanvasInState(next);
    if (next) {
      setPresent(true);
      setDrawings((n) => n + 1);
    }
  }, []);
  const setGraphGone = React.useCallback(() => setPresent(false), []);
  const graph = graphState(present, canvasIn);
  /** The focus inside a box whose canvas was taken out, until the box is
   * filled and in sight again. */
  const heldRef = React.useRef<{ box: BarBox; focus: HeldFocus } | null>(null);
  // Focus the person puts anywhere, or a press anywhere, ends the focus
  // owed to a box; so does the graph going away.
  React.useEffect(() => {
    const drop = (): void => {
      heldRef.current = null;
    };
    document.addEventListener("focusin", drop, { capture: true });
    document.addEventListener("pointerdown", drop, { capture: true });
    return () => {
      document.removeEventListener("focusin", drop, { capture: true });
      document.removeEventListener("pointerdown", drop, { capture: true });
    };
  }, []);
  React.useEffect(() => {
    if (graph === "absent") heldRef.current = null;
  }, [graph]);
  // A person's choice of box ends any focus still owed to an earlier one.
  const setOpen = React.useCallback((box: BarBox | null) => {
    heldRef.current = null;
    setOpenState(box);
  }, []);
  // A box the graph fills stays open while the graph is rebuilt, saying so.
  // With no graph at all it is not shown until there is one again.
  const shown =
    layout.bar && open !== null && boxState(open, graph) !== "absent"
      ? open
      : null;
  const shownRef = React.useRef(shown);
  shownRef.current = shown;
  const closeBox = React.useCallback(() => {
    const was = shownRef.current;
    setOpen(null);
    if (was !== null) triggerOf(was)?.focus();
  }, [setOpen]);
  const holdBoxFocus = React.useCallback(() => {
    const box = boxWithFocus(hosts);
    if (box === null || !graphFills(box)) return;
    const focus = focusIn(hosts[box]);
    if (focus !== null) heldRef.current = { box, focus };
  }, [hosts]);
  // The focus a rebuild took from a box comes back once the box is filled
  // and in sight, unless the person has put it somewhere since: to the same
  // element; where that cannot take it, to the box's button; with no bar, to
  // the first element in the box that can; else to the canvas. Focus that was
  // in a box never ends on the page's body.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `drawings` is the signal that the box was filled again
  React.useLayoutEffect(() => {
    const held = heldRef.current;
    if (held === null) return;
    const inSight = !layout.bar || shown === held.box;
    const host = hosts[held.box];
    if (!inSight || host.childElementCount === 0) return;
    heldRef.current = null;
    const active = document.activeElement;
    if (active !== null && active !== document.body) return;
    const element = sameElementIn(host, held.focus.element);
    if (element !== null && canTakeFocus(element)) {
      giveFocusBack({ ...held.focus, element });
      if (document.activeElement === element) return;
    }
    const next =
      triggerOf(held.box) ??
      firstFocusableIn(host) ??
      frameRef.current?.querySelector<HTMLElement>('[role="application"]') ??
      null;
    next?.focus();
  }, [drawings, shown, layout.bar, hosts]);
  // Focus in a box of the docked column as the frame narrows: that box opens
  // from the bar, so the focus and a field's caret move with it. A box that
  // cannot open hands the focus to its button, and says so.
  const [wasBar, setWasBar] = React.useState(layout.bar);
  const [closedWithFocus, setClosedWithFocus] = React.useState<BarBox | null>(
    null,
  );
  const [said, setSaid] = React.useState("");
  const saidRef = React.useRef(said);
  saidRef.current = said;
  /** Each time words are to be said, even the same words again. */
  const [saying, setSaying] = React.useState<{
    readonly words: string;
    readonly count: number;
  }>({ words: "", count: 0 });
  if (wasBar !== layout.bar) {
    setWasBar(layout.bar);
    const box = layout.bar ? boxWithFocus(hosts) : null;
    if (box !== null && boxState(box, graph) !== "absent") setOpenState(box);
    else if (box !== null) setClosedWithFocus(box);
  }
  React.useLayoutEffect(() => {
    if (closedWithFocus === null) return;
    setClosedWithFocus(null);
    triggerOf(closedWithFocus)?.focus();
    const words = `${NAMES[closedWithFocus].name} is closed in the bar. Focus is on its button.`;
    setSaying((was) => ({ words, count: was.count + 1 }));
  }, [closedWithFocus]);
  // A line already there is emptied for one tick first, so words said again
  // while it stands are heard as a change and read again. Each line stays its
  // whole time, then is cleared.
  React.useEffect(() => {
    if (saying.count === 0) return;
    let put: ReturnType<typeof setTimeout> | undefined;
    if (saidRef.current === "") setSaid(saying.words);
    else {
      setSaid("");
      put = setTimeout(() => setSaid(saying.words), 0);
    }
    const clear = setTimeout(() => setSaid(""), SAID_MS);
    return () => {
      clearTimeout(put);
      clearTimeout(clear);
    };
  }, [saying]);
  const bar = React.useMemo<GraphBarState>(
    () => ({
      open: shown,
      setOpen,
      closeBox,
      ingestRun,
      setIngestRun,
      graph,
      setCanvasIn,
      setGraphGone,
      holdBoxFocus,
      openConcept,
      setOpenConcept,
    }),
    [
      shown,
      setOpen,
      closeBox,
      ingestRun,
      graph,
      setCanvasIn,
      setGraphGone,
      holdBoxFocus,
      openConcept,
    ],
  );
  const wide = !layout.bar;
  return (
    <GraphLayoutProvider value={layout}>
      <GraphHostsProvider value={hosts}>
        <GraphBarProvider value={bar}>
          <BarDismiss />
          {/* Says where focus went when a move of the frame took it. */}
          <span className="sr-only" role="status" data-testid="graph-said">
            {said}
          </span>
          <div
            ref={setFrame}
            className={`relative flex h-dvh w-full overflow-hidden ${
              wide ? "flex-row" : "flex-col"
            }`}
            data-graph-band={layout.band}
            data-testid="graph-frame"
          >
            {wide ? (
              <aside
                aria-label="Graph tools"
                className="flex w-[18rem] shrink-0 flex-col gap-2 overflow-y-auto border-r border-border bg-background p-2"
                data-testid="graph-dock"
              >
                {BAR_BOXES.map((box) => (
                  <BoxPlace
                    key={box}
                    box={box}
                    state={boxState(box, graph)}
                    className={dockBoxClass(boxState(box, graph))}
                    live={false}
                  />
                ))}
              </aside>
            ) : (
              <GraphBar rows={layout.barRows === 2 ? 2 : 1} />
            )}
            <div className="relative flex min-h-0 min-w-0 flex-1 flex-col">
              {wide && (
                <div
                  className="relative z-40 flex shrink-0 items-center gap-2 border-b border-border bg-background px-2 py-1"
                  data-testid="graph-search-row"
                >
                  <HostSlot part="search" className="flex min-w-0 flex-1" />
                  <HostSlot part="kind" className="flex w-40 shrink-0" />
                </div>
              )}
              <div className="relative min-h-0 flex-1">
                {children}
                {!wide &&
                  BAR_BOXES.map((box) => (
                    <BoxPlace
                      key={box}
                      box={box}
                      state={boxState(box, graph)}
                      className={barBoxClass(box, shown)}
                      live={shown === box}
                    />
                  ))}
              </div>
            </div>
          </div>
        </GraphBarProvider>
      </GraphHostsProvider>
    </GraphLayoutProvider>
  );
}
