import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/components/ui/resizable";
import { ViewSlot } from "@/modules/workbench/keepAlive";
import { type MainViews, TABS_VIEW } from "@/modules/workbench/mainViews";
import { Fragment, type ReactNode, useEffect, useRef } from "react";
import type { PanelImperativeHandle } from "react-resizable-panels";
import { holdFocus } from "./holdFocus";

/** A minimized view's edge: wide enough to read and to hit (WCAG 2.2 target size). */
export const MINIMIZED_EDGE_PX = 28;

/** What a restored view takes back when it has no width of its own to return to. */
const RESTORED_SHARE = 0.35;

/** Below this a view's buttons drop their words (`FrameButton`, 15rem). */
const USABLE_PX = 320;

/**
 * Each view's width when it was last minimized. Outlives the panel shell,
 * which is re-created when a view moves across the tab stack.
 */
const widthBeforeMinimize = new Map<string, number>();

/**
 * The width a restored view comes back at, in pixels: the width the user
 * left it at, else a share wide enough for its words — never more than half
 * the row, so its neighbours keep theirs.
 */
export function restoredWidth(
  last: number | undefined,
  groupPx: number,
): number {
  if (last !== undefined) return last;
  return Math.max(groupPx * RESTORED_SHARE, Math.min(USABLE_PX, groupPx / 2));
}

/** A focus request for one view's edge, re-sent by bumping `seq`. */
export type EdgeFocus = { id: string; seq: number } | null;

type Props = {
  views: MainViews;
  /** The tab stack. It never moves in the DOM, so its terminals and previews never reload. */
  tabs: ReactNode;
  nameOf: (id: string) => string;
  onRestore: (id: string) => void;
  edgeFocus: EdgeFocus;
};

/**
 * The main area: the tab stack plus any views opened beside it, left to
 * right. Views left of the tab stack and views right of it render in two
 * separate lists, so moving a view across it re-creates only that view's
 * panel shell; its content lives in a {@link ViewSlot} and keeps its state.
 */
export function MainViewsArea({
  views,
  tabs,
  nameOf,
  onRestore,
  edgeFocus,
}: Props) {
  const at = views.order.indexOf(TABS_VIEW);
  const left = views.order.slice(0, at);
  const right = views.order.slice(at + 1);
  const panelSet = views.order.join(",");
  const panel = (id: string) => (
    <ViewPanel
      id={id}
      panelSet={panelSet}
      name={nameOf(id)}
      minimized={views.minimized.includes(id)}
      onRestore={() => onRestore(id)}
      edgeFocusSeq={edgeFocus?.id === id ? edgeFocus.seq : null}
    />
  );
  return (
    <ResizablePanelGroup orientation="horizontal" className="min-h-0">
      {left.map((id) => (
        <Fragment key={id}>
          {panel(id)}
          <ResizableHandle withHandle />
        </Fragment>
      ))}
      <ResizablePanel id="main-tabs" minSize="25%">
        <div className="h-full min-h-0" data-main-view={TABS_VIEW}>
          {tabs}
        </div>
      </ResizablePanel>
      {right.map((id) => (
        <Fragment key={id}>
          <ResizableHandle withHandle />
          {panel(id)}
        </Fragment>
      ))}
    </ResizablePanelGroup>
  );
}

function ViewPanel({
  id,
  panelSet,
  name,
  minimized,
  onRestore,
  edgeFocusSeq,
}: {
  id: string;
  /** The main area's views, in order: a change re-lays out the whole row. */
  panelSet: string;
  name: string;
  minimized: boolean;
  onRestore: () => void;
  edgeFocusSeq: number | null;
}) {
  const panelRef = useRef<PanelImperativeHandle | null>(null);
  const edgeRef = useRef<HTMLButtonElement | null>(null);
  const applied = useRef(minimized);

  // Only a change is applied: a panel mounts at the size its state asks for.
  useEffect(() => {
    if (applied.current === minimized) return;
    applied.current = minimized;
    if (minimized) {
      const p = panelRef.current;
      if (p && !p.isCollapsed())
        widthBeforeMinimize.set(id, p.getSize().inPixels);
    }
    // The group takes the panel's new `collapsible` on its next frame; a
    // collapse asked before then is a silent no-op.
    const frame = requestAnimationFrame(() => {
      const p = panelRef.current;
      if (!p) return;
      try {
        if (minimized) p.collapse();
        else {
          const { asPercentage, inPixels } = p.getSize();
          const groupPx =
            asPercentage > 0 ? (inPixels * 100) / asPercentage : 0;
          p.resize(
            groupPx > 0
              ? `${restoredWidth(widthBeforeMinimize.get(id), groupPx)}px`
              : `${RESTORED_SHARE * 100}%`,
          );
        }
      } catch (e) {
        console.warn(`main view ${id}: size not applied`, e);
      }
      if (minimized && !p.isCollapsed())
        console.warn(`main view ${id}: did not minimize`, p.getSize());
    });
    return () => cancelAnimationFrame(frame);
  }, [id, minimized]);

  // When a view opens, closes or moves, the group lays the row out again from
  // the sizes it last held for that set of views — which can widen a folded
  // edge into a blank column. A folded view folds again.
  const seenSet = useRef(panelSet);
  useEffect(() => {
    if (seenSet.current === panelSet) return;
    seenSet.current = panelSet;
    if (!minimized) return;
    const frame = requestAnimationFrame(() => {
      const p = panelRef.current;
      if (p && !p.isCollapsed()) p.collapse();
    });
    return () => cancelAnimationFrame(frame);
  }, [panelSet, minimized]);

  useEffect(() => {
    if (edgeFocusSeq === null) return;
    holdFocus(edgeRef.current);
  }, [edgeFocusSeq]);

  // Collapsible ONLY while minimized, so neither a drag nor a crowded row can
  // fold a view the user did not minimize.
  return (
    <ResizablePanel
      id={`main-${id}`}
      panelRef={panelRef}
      defaultSize={minimized ? `${MINIMIZED_EDGE_PX}px` : undefined}
      minSize="20%"
      collapsible={minimized}
      collapsedSize={MINIMIZED_EDGE_PX}
    >
      <div
        className="relative h-full min-h-0"
        data-main-view={id}
        data-minimized={minimized ? "true" : undefined}
      >
        {minimized ? (
          <button
            ref={edgeRef}
            type="button"
            aria-label={`Show ${name.toLowerCase()}`}
            title={`Show ${name.toLowerCase()}`}
            onClick={onRestore}
            className="flex h-full w-full cursor-pointer items-center justify-center border-border/60 bg-card text-[0.625rem] font-medium text-muted-foreground outline-none hover:bg-foreground/[0.045] hover:text-foreground focus-visible:ring-2 focus-visible:ring-primary/40"
          >
            <span style={{ writingMode: "vertical-rl" }}>{name}</span>
          </button>
        ) : (
          <ViewSlot id={id} />
        )}
      </div>
    </ResizablePanel>
  );
}
