import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/components/ui/resizable";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import {
  type ReactNode,
  type RefObject,
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import type {
  GroupImperativeHandle,
  Layout,
  LayoutChangedMeta,
  PanelImperativeHandle,
  PanelSize,
} from "react-resizable-panels";
import {
  foldLayout,
  planWindowFolds,
  rowOf,
  sizeSetByPerson,
  useGiveBack,
} from "./giveBack";

/** Below 768 CSS px a docked sidebar leaves the workspace too narrow to use. */
export const COMPACT_QUERY = "(max-width: 767.98px)";

function compactQuery(): MediaQueryList | null {
  return typeof window.matchMedia === "function"
    ? window.matchMedia(COMPACT_QUERY)
    : null;
}

function subscribeCompact(onChange: () => void): () => void {
  const mq = compactQuery();
  if (!mq) return () => {};
  mq.addEventListener("change", onChange);
  return () => mq.removeEventListener("change", onChange);
}

function compactSnapshot(): boolean {
  return isPhoneBuild();
}

/**
 * Phone layout: the mobile build, in every orientation. A phone in landscape
 * is wider than the breakpoint and still has no pointer, no hardware Ctrl and
 * no room for a docked sidebar, so width must not decide it. A narrow desktop
 * window stays the desktop app.
 */
export function useCompactLayout(): boolean {
  return useSyncExternalStore(subscribeCompact, compactSnapshot, () => false);
}

/**
 * Two docked sidebars plus a usable workspace need this much window. Below it,
 * where no layout was saved, the second one starts FOLDED to its edge — still
 * declared, still one click away, just not taking space the workspace needs.
 * A saved layout starts as it was saved.
 *
 * NOT phone chrome: a narrow desktop window keeps the desktop layout, and this
 * changes only which sidebar holds the space it has.
 */
export const BOTH_SIDEBARS_QUERY = "(min-width: 1024px)";

function fitQuery(): MediaQueryList | null {
  return typeof window.matchMedia === "function"
    ? window.matchMedia(BOTH_SIDEBARS_QUERY)
    : null;
}

export function useBothSidebarsFit(): boolean {
  return useSyncExternalStore(
    (onChange) => {
      const mq = fitQuery();
      if (!mq) return () => {};
      mq.addEventListener("change", onChange);
      return () => mq.removeEventListener("change", onChange);
    },
    () => fitQuery()?.matches ?? true,
    () => true,
  );
}

/**
 * One sidebar toggle for both layouts: the docked panel on desktop, the
 * drawer when compact. `closeDrawerAfter` wraps an open-file/diff action so
 * the drawer gets out of the way of what was just opened.
 */
export function useSidebarDrawer(compact: boolean, toggleDocked: () => void) {
  const [open, setOpen] = useState(false);
  const toggleSidebar = useCallback(() => {
    if (compact) setOpen((o) => !o);
    else toggleDocked();
  }, [compact, toggleDocked]);
  const closeDrawerAfter = useCallback(
    <A extends unknown[]>(fn: (...args: A) => void) =>
      (...args: A) => {
        fn(...args);
        setOpen(false);
      },
    [],
  );
  return {
    // A drawer left open on the phone must not reappear after a round trip
    // through the desktop width.
    drawerOpen: compact && open,
    setDrawerOpen: setOpen,
    toggleSidebar,
    closeDrawerAfter,
  };
}

export type DockedSidebar = {
  /** Stable panel id — NOT the side, which the declaration may swap. */
  id: string;
  panelRef: RefObject<PanelImperativeHandle | null>;
  /** The size it starts at; read only when the panel mounts. */
  defaultSize: string;
  /** The least it can be dragged to before it folds, px. */
  minPx: number;
  maxSize: string;
  /** Folded width. A thin edge stays clickable; 0 needs another way back. */
  collapsedSize: number;
  /** Every size the panel is drawn at, whoever caused it. */
  onResize: (size: PanelSize) => void;
  /** The size the person set by dragging or with the keys: the one to keep. */
  onSizedByPerson: (size: PanelSize) => void;
  /** The width the person last set, px, to draw it at whenever it fits. */
  wantedPx: () => number;
  /** The person left it open: a fold the window forced is undone with room. */
  openByPerson: () => boolean;
  content: ReactNode;
};

/** The least share of the row the workspace keeps (its `minSize`). */
const WORKSPACE_MIN_SHARE = 0.3;
/** The workspace panel: what a fold gives the folded sidebar's room to. */
const WORKSPACE_ID = "workspace";

/**
 * Keeps each sidebar at the width the person gave it (DL-606): only their own
 * drag or key is kept as their size, and a width or a fold a narrow window
 * forced is given back once there is room, never saved over theirs.
 */
function useSizesThePersonSet(
  docked: readonly [DockedSidebar, DockedSidebar],
  workspaceMinShare: number,
  group: RefObject<HTMLDivElement | null>,
  groupHandle: RefObject<GroupImperativeHandle | null>,
): (layout: Layout, meta: LayoutChangedMeta) => void {
  const latest = useRef(docked);
  latest.current = docked;
  const giveBack = useGiveBack();
  const fold = useRef(0);
  useEffect(() => () => cancelAnimationFrame(fold.current), []);
  return useCallback(
    (layout: Layout, meta: LayoutChangedMeta) => {
      const panels = () =>
        latest.current.flatMap((d) => {
          const panel = d.panelRef.current;
          return panel === null ? [] : [{ d, panel }];
        });
      if (meta.isUserInteraction) {
        for (const { d, panel } of panels())
          d.onSizedByPerson(
            sizeSetByPerson(layout, group.current, d.id, panel),
          );
        return;
      }
      // The row this report was laid out for. A window that moved again
      // before the frame below has a row the layout has not measured yet:
      // an ask made then is scaled by the layout from the old row to the new
      // one, overflows it, and folds both sidebars inside its own report. The
      // layout reports the new row too; the ask waits for that report.
      const reported = group.current?.offsetWidth ?? 0;
      const current = () => (group.current?.offsetWidth ?? 0) === reported;
      // A window too narrow for the sidebars open folds one, rather than
      // the layout drawing each under its least. Outside the layout's own
      // report, as a give-back is asked.
      cancelAnimationFrame(fold.current);
      fold.current = requestAnimationFrame(() => {
        if (!current()) return;
        const open = panels();
        const row = rowOf(open.map(({ panel }) => panel));
        const sidebars = open.map(({ d, panel }) => ({
          id: d.id,
          minPx: d.minPx,
          collapsedPx: d.collapsedSize,
          collapsed: panel.isCollapsed(),
          fold: false,
        }));
        const folds = planWindowFolds(row, sidebars, workspaceMinShare);
        const handle = groupHandle.current;
        if (folds.length === 0 || handle === null) return;
        for (const i of folds) sidebars[i].fold = true;
        handle.setLayout(
          foldLayout(handle.getLayout(), row, sidebars, WORKSPACE_ID),
        );
      });
      giveBack(
        () =>
          (current() ? panels() : []).map(({ d, panel }) => ({
            panel,
            wantPx: d.wantedPx(),
            open: d.openByPerson(),
          })),
        workspaceMinShare,
      );
    },
    [giveBack, workspaceMinShare, group, groupHandle],
  );
}

/**
 * One docked sidebar. Its start size is read once, when it mounts: the layout
 * takes any change to a panel's props as the panel joining again, and lays
 * the row it saved for the old window width out against the width now. A
 * window narrowing just before that folds by the old shares, so the second
 * sidebar folds where the first should, and nothing gives it back.
 */
function SidebarPanel({ dock }: { dock: DockedSidebar }) {
  const [defaultSize] = useState(dock.defaultSize);
  return (
    <ResizablePanel
      id={dock.id}
      panelRef={dock.panelRef}
      defaultSize={defaultSize}
      minSize={`${dock.minPx}px`}
      maxSize={dock.maxSize}
      collapsible
      collapsedSize={dock.collapsedSize}
      // The window growing or shrinking moves the workspace's edge, never the
      // sidebar's width.
      groupResizeBehavior="preserve-pixel-size"
      onResize={dock.onResize}
    >
      {/* The sidebars' own text size, when the person gave them one. */}
      <div data-font-surface="sidebar" className="contents">
        {dock.content}
      </div>
    </ResizablePanel>
  );
}

type Props = {
  compact: boolean;
  drawerOpen: boolean;
  onDrawerOpenChange: (open: boolean) => void;
  /** In screen order, left to right. The declaration decides that order. */
  docked: readonly [DockedSidebar, DockedSidebar];
  /** The one drawer the phone gets — never one per sidebar. */
  drawer: ReactNode;
  workspace: ReactNode;
};

/**
 * The group stays mounted in both layouts and the workspace panel keeps its
 * slot, so rotating across the breakpoint never remounts terminals or editors.
 * Both sidebars keep their panel ids whichever side they are on, so swapping
 * sides reorders the group without remounting either one's contents.
 */
export function WorkspaceLayout({
  compact,
  drawerOpen,
  onDrawerOpenChange,
  docked,
  drawer,
  workspace,
}: Props) {
  const [leading, trailing] = docked;
  const group = useRef<HTMLDivElement | null>(null);
  const groupHandle = useRef<GroupImperativeHandle | null>(null);
  const onLayoutChanged = useSizesThePersonSet(
    docked,
    WORKSPACE_MIN_SHARE,
    group,
    groupHandle,
  );
  return (
    <>
      <ResizablePanelGroup
        orientation="horizontal"
        className="min-h-0 flex-1"
        elementRef={group}
        groupRef={groupHandle}
        onLayoutChanged={onLayoutChanged}
      >
        {/* Keyed by id, so a swap of sides moves each sidebar whole. */}
        {compact ? null : <SidebarPanel key={leading.id} dock={leading} />}
        {compact ? null : <ResizableHandle withHandle />}
        <ResizablePanel
          id={WORKSPACE_ID}
          defaultSize={compact ? "100%" : "60%"}
          minSize={`${WORKSPACE_MIN_SHARE * 100}%`}
        >
          {workspace}
        </ResizablePanel>
        {compact ? null : <ResizableHandle withHandle />}
        {compact ? null : <SidebarPanel key={trailing.id} dock={trailing} />}
      </ResizablePanelGroup>
      {compact ? (
        <Sheet open={drawerOpen} onOpenChange={onDrawerOpenChange}>
          <SheetContent
            side="left"
            showCloseButton={false}
            aria-describedby={undefined}
            className="w-[85%] max-w-sm gap-0 pt-[var(--safe-top)] pb-[var(--safe-bottom)] pl-[var(--safe-left)]"
          >
            <SheetTitle className="sr-only">Sidebar</SheetTitle>
            <div data-font-surface="sidebar" className="min-h-0 flex-1">
              {drawer}
            </div>
          </SheetContent>
        </Sheet>
      ) : null}
    </>
  );
}
