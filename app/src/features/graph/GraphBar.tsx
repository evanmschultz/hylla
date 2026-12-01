/**
 * The graph's frame, by band (`graphLayout.ts`).
 *
 * - The bar, in the narrow and phone bands: the search field, the kind filter
 *   and one button per box. A button opens its box under the bar and closes it
 *   again; Escape and a click outside close it too, and only one box is open
 *   at a time. Nothing floats over the canvas until a person asks. The narrow
 *   band puts it all in one row; the phone puts the search field alone in the
 *   first row and the rest in the second.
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
  barBoxClass,
  barBoxId,
  boxReady,
  createGraphHosts,
  DOCK_BOX_CLASS,
  GraphBarProvider,
  type GraphBarState,
  GraphHostsProvider,
  type GraphLayout,
  GraphLayoutProvider,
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

/** Why a box the graph fills does not open while the graph is empty or
 * loading. */
const NOT_DRAWN = "Nothing to show until the graph is drawn.";

/** Marks a bar button, so a click on one is not a click outside its box. */
const TRIGGER = "data-graph-bar-trigger";

/** The bar's button for `box`, while the bar is drawn. */
function triggerOf(box: BarBox): HTMLElement | null {
  return document.querySelector<HTMLElement>(`[${TRIGGER}="${box}"]`);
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
    const box = (): HTMLElement | null =>
      document.getElementById(barBoxId(open));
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
 * between them moves nothing.
 */
export function GraphBar({ rows }: { rows: 1 | 2 }): React.ReactElement {
  const { open, setOpen, ingestRun, drawn } = useGraphBar();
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
        {/* Why a box's button does nothing yet, read with the button. */}
        <span id={notDrawnId} className="sr-only">
          {NOT_DRAWN}
        </span>
        {BAR_BOXES.map((box) => {
          const name = barButtonName(box, ingestRun);
          const running = box === "ingest" && ingestRun !== null;
          // A box the graph fills is empty until the graph is drawn: its
          // button stays in reach, muted, and says why instead of opening.
          const ready = boxReady(box, drawn);
          return (
            <Button
              key={box}
              type="button"
              variant="ghost"
              size="icon"
              className="relative"
              aria-label={name}
              title={ready ? name : `${name}: ${NOT_DRAWN}`}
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
  const [open, setOpen] = React.useState<BarBox | null>(null);
  const [ingestRun, setIngestRun] = React.useState<string | null>(null);
  const [drawn, setDrawn] = React.useState(false);
  // A box the graph fills closes when the graph goes, never left open empty,
  // and does not open again by itself when the graph comes back.
  const shown =
    layout.bar && open !== null && boxReady(open, drawn) ? open : null;
  React.useEffect(() => {
    if (open !== null && !boxReady(open, drawn)) setOpen(null);
  }, [open, drawn]);
  const shownRef = React.useRef(shown);
  shownRef.current = shown;
  const closeBox = React.useCallback(() => {
    const was = shownRef.current;
    setOpen(null);
    if (was !== null) triggerOf(was)?.focus();
  }, []);
  const bar = React.useMemo<GraphBarState>(
    () => ({
      open: shown,
      setOpen,
      closeBox,
      ingestRun,
      setIngestRun,
      drawn,
      setDrawn,
    }),
    [shown, closeBox, ingestRun, drawn],
  );
  const wide = !layout.bar;
  return (
    <GraphLayoutProvider value={layout}>
      <GraphHostsProvider value={hosts}>
        <GraphBarProvider value={bar}>
          <BarDismiss />
          <div
            ref={rootRef}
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
                  <HostSlot key={box} part={box} className={DOCK_BOX_CLASS} />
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
                    <HostSlot
                      key={box}
                      part={box}
                      className={barBoxClass(box, shown)}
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
