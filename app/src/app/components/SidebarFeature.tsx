import type { FeatureKind } from "@/modules/tabs";
import { ViewSlot } from "@/modules/workbench/keepAlive";
import { useEffect, useRef } from "react";
import { holdFocus } from "./holdFocus";

type Props = {
  kind: FeatureKind;
  /** The sidebar view id the kept view renders under. */
  viewId: string;
  /** The sidebar's own name for the view, as its rail shows it. */
  label: string;
  /** Open in the main area, so the sidebar holds only a way back to it. */
  inMain: boolean;
  /** Changes to a number when focus should land here. */
  focusKey: number | null;
  onExpand: () => void;
  onGoTo: () => void;
  onMoveHere: () => void;
};

/** The view's name over its stand-in: a panel title, the size of every panel's. */
function PanelTitle({ label }: { label: string }) {
  return (
    <h2 data-panel-title="" className="text-panel text-foreground">
      {label}
    </h2>
  );
}

const quiet =
  "w-full cursor-pointer rounded-md border border-border/60 bg-card px-3 py-2 text-label text-foreground outline-none hover:bg-foreground/[0.06] focus-visible:ring-2 focus-visible:ring-primary/40";

/**
 * Measured at sidebar width (220-480px): the board fits; the graph's floating
 * panes cover its whole canvas. Its panes lay out by the window, not their own
 * box, so the graph stays wide-only until they use container queries.
 */
export const LIVE_IN_SIDEBAR: Record<FeatureKind, boolean> = {
  kanban: true,
  graph: false,
};

/**
 * A Hylla view in its sidebar. It is in ONE place at a time: the live view
 * when it runs here, a way back to it when it runs in the main area.
 */
export function SidebarFeature({
  kind,
  viewId,
  label,
  inMain,
  focusKey,
  onExpand,
  onGoTo,
  onMoveHere,
}: Props) {
  const lower = label.toLowerCase();
  if (inMain) {
    return (
      <div className="flex h-full min-h-0 flex-col gap-3 p-3">
        <PanelTitle label={label} />
        <p className="text-body text-muted-foreground">
          Open in the main area.
        </p>
        <button type="button" className={quiet} onClick={onGoTo}>
          Go to it
        </button>
        <button
          type="button"
          className={quiet}
          aria-label={`Move ${lower} here`}
          onClick={onMoveHere}
        >
          Move it here
        </button>
      </div>
    );
  }
  if (LIVE_IN_SIDEBAR[kind]) return <ViewSlot id={viewId} />;
  return (
    <NeedsRoom
      label={label}
      lower={lower}
      onExpand={onExpand}
      focusKey={focusKey}
    />
  );
}

function NeedsRoom({
  label,
  lower,
  onExpand,
  focusKey,
}: {
  label: string;
  lower: string;
  onExpand: () => void;
  focusKey: number | null;
}) {
  const ref = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (focusKey === null) return;
    holdFocus(ref.current);
  }, [focusKey]);
  return (
    <div className="flex h-full flex-col gap-3 p-3">
      <PanelTitle label={label} />
      <p className="text-body text-muted-foreground">
        The {lower} needs more room.
      </p>
      <button
        ref={ref}
        type="button"
        className={quiet}
        aria-label={`Open ${lower} in the main area`}
        onClick={onExpand}
      >
        Open in the main area
      </button>
    </div>
  );
}
