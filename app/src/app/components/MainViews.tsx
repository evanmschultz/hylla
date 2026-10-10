import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/components/ui/resizable";
import { ViewSlot } from "@/modules/workbench/keepAlive";
import { type MainViews, TABS_VIEW } from "@/modules/workbench/mainViews";
import { saveUiSize, uiSize } from "@/modules/workbench/store";
import { Fragment, type ReactNode, useEffect, useRef } from "react";
import type {
  Layout,
  LayoutChangedMeta,
  PanelImperativeHandle,
} from "react-resizable-panels";
import { holdFocus } from "./holdFocus";

/** A minimized view's edge: wide enough to read and to hit (WCAG 2.2 target size). */
export const MINIMIZED_EDGE_PX = 28;

/** What a restored view takes back when it has no width of its own to return to. */
const RESTORED_SHARE = 0.35;

/** Below this a view's buttons drop their words (`FrameButton`, 15rem). */
const USABLE_PX = 320;

/**
 * The name a view's width is kept under, with the rest of the layout
 * (`ui.workbench`), so it outlives the panel shell, which is re-created when
 * a view moves across the tab stack, and a restart.
 */
function sizeKey(id: string): string {
  return `main-${id}`;
}

/**
 * Each view's width when it was last minimized, for a view whose width the
 * person never set: it comes back as it was. Outlives the panel shell.
 */
const widthBeforeMinimize = new Map<string, number>();

/**
 * The width a restored view comes back at, in pixels: the width the person
 * set, else a share wide enough for its words — never more than half the
 * row, so its neighbours keep theirs.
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
  // Each open view's panel, for the widths the person set.
  const shells = useRef(new Map<string, PanelImperativeHandle>()).current;
  const minimizedNow = useRef(views.minimized);
  minimizedNow.current = views.minimized;
  // The row's width and views when the person's widths were last asked back:
  // once per layout of the row, after the group has laid it out, so a width
  // that cannot fit is drawn smaller and asked for no more until the row
  // changes again (DL-606).
  const askedFor = useRef<{ row: number; set: string } | null>(null);
  const frame = useRef(0);
  useEffect(() => () => cancelAnimationFrame(frame.current), []);
  const onLayoutChanged = (_layout: Layout, meta: LayoutChangedMeta) => {
    const open = () =>
      [...shells].filter(
        ([id, p]) => !minimizedNow.current.includes(id) && !p.isCollapsed(),
      );
    if (meta.isUserInteraction) {
      for (const [id, p] of open())
        saveUiSize(sizeKey(id), p.getSize().inPixels);
      return;
    }
    // Asked on the next frame, outside the group's own report: a resize
    // asked inside it is reported again inside it.
    cancelAnimationFrame(frame.current);
    frame.current = requestAnimationFrame(() => {
      const now = open();
      const sized = now.find(([, p]) => p.getSize().asPercentage > 0)?.[1];
      if (sized === undefined) return;
      const { inPixels, asPercentage } = sized.getSize();
      const row = (inPixels * 100) / asPercentage;
      const was = askedFor.current;
      if (was !== null && was.set === panelSet && Math.abs(was.row - row) < 2)
        return;
      askedFor.current = { row, set: panelSet };
      for (const [id, p] of now) {
        const want = uiSize(sizeKey(id));
        if (want !== undefined && Math.abs(p.getSize().inPixels - want) > 1)
          p.resize(`${want}px`);
      }
    });
  };
  const panel = (id: string) => (
    <ViewPanel
      id={id}
      panelSet={panelSet}
      name={nameOf(id)}
      minimized={views.minimized.includes(id)}
      onRestore={() => onRestore(id)}
      edgeFocusSeq={edgeFocus?.id === id ? edgeFocus.seq : null}
      shells={shells}
    />
  );
  return (
    <ResizablePanelGroup
      orientation="horizontal"
      className="min-h-0"
      onLayoutChanged={onLayoutChanged}
    >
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
  shells,
}: {
  id: string;
  /** The main area's views, in order: a change re-lays out the whole row. */
  panelSet: string;
  name: string;
  minimized: boolean;
  onRestore: () => void;
  edgeFocusSeq: number | null;
  /** Where the row finds this view's panel, by its id. */
  shells: Map<string, PanelImperativeHandle>;
}) {
  const panelRef = useRef<PanelImperativeHandle | null>(null);
  const edgeRef = useRef<HTMLButtonElement | null>(null);
  const applied = useRef(minimized);
  // Kept for the row while this shell is drawn.
  useEffect(() => {
    const p = panelRef.current;
    if (p === null) return;
    shells.set(id, p);
    return () => {
      if (shells.get(id) === p) shells.delete(id);
    };
  }, [id, shells]);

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
              ? `${restoredWidth(
                  uiSize(sizeKey(id)) ?? widthBeforeMinimize.get(id),
                  groupPx,
                )}px`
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

  // The width the person last set, which a view opens at.
  const stored = uiSize(sizeKey(id));
  // Collapsible ONLY while minimized, so neither a drag nor a crowded row can
  // fold a view the user did not minimize.
  return (
    <ResizablePanel
      id={`main-${id}`}
      panelRef={panelRef}
      defaultSize={
        minimized
          ? `${MINIMIZED_EDGE_PX}px`
          : stored === undefined
            ? undefined
            : `${stored}px`
      }
      minSize="20%"
      collapsible={minimized}
      collapsedSize={MINIMIZED_EDGE_PX}
      // The window growing or shrinking moves the tab stack's edge, never a
      // view's width (DL-606).
      groupResizeBehavior="preserve-pixel-size"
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
