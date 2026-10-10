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
  Layout,
  LayoutChangedMeta,
  PanelImperativeHandle,
  PanelSize,
} from "react-resizable-panels";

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
 * Two docked sidebars plus a usable workspace need this much window. Below it
 * the second one starts FOLDED to its edge — still declared, still one click
 * away, just not taking space the workspace needs.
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
  defaultSize: string;
  minSize: string;
  maxSize: string;
  /** Folded width. A thin edge stays clickable; 0 needs another way back. */
  collapsedSize: number;
  /** Every size the panel is drawn at, whoever caused it. */
  onResize: (size: PanelSize) => void;
  /** The size the person set by dragging or with the keys: the one to keep. */
  onSizedByPerson: (size: PanelSize) => void;
  /** The width the person last set, px, to draw it at whenever it fits. */
  wantedPx: () => number;
  content: ReactNode;
};

/**
 * Keeps each sidebar at the width the person gave it (DL-606): only their own
 * drag or key is kept as their size, and a width a narrow window forced is
 * given back once there is room, never saved over theirs.
 */
function useSizesThePersonSet(
  docked: readonly [DockedSidebar, DockedSidebar],
): (layout: Layout, meta: LayoutChangedMeta) => void {
  const latest = useRef(docked);
  latest.current = docked;
  // The row's width when the person's widths were last asked back, and how
  // often at that width. Asked at most twice per width the row is laid out
  // at, after the group has laid it out: a window still moving can lay the
  // row out again over the first ask, and a width that cannot fit is drawn
  // smaller and asked for no more until the row changes again.
  const askedAt = useRef<{ row: number; times: number } | null>(null);
  const frame = useRef(0);
  useEffect(() => () => cancelAnimationFrame(frame.current), []);
  return useCallback((_layout: Layout, meta: LayoutChangedMeta) => {
    const panels = () =>
      latest.current.flatMap((d) => {
        const panel = d.panelRef.current;
        return panel === null ? [] : [{ d, panel, size: panel.getSize() }];
      });
    if (meta.isUserInteraction) {
      for (const { d, size } of panels()) d.onSizedByPerson(size);
      return;
    }
    // Asked on the next frame, outside the group's own report: a resize
    // asked inside it is reported again inside it.
    cancelAnimationFrame(frame.current);
    frame.current = requestAnimationFrame(() => {
      const now = panels();
      const sized = now.find((p) => p.size.asPercentage > 0);
      if (sized === undefined) return;
      const row = (sized.size.inPixels * 100) / sized.size.asPercentage;
      const off = now.filter(
        ({ d, panel, size }) =>
          !panel.isCollapsed() && Math.abs(size.inPixels - d.wantedPx()) > 1,
      );
      if (off.length === 0) return;
      const was = askedAt.current;
      const sameRow = was !== null && Math.abs(was.row - row) < 2;
      if (sameRow && was.times >= 2) return;
      askedAt.current = { row, times: sameRow ? was.times + 1 : 1 };
      for (const { d, panel } of off) panel.resize(`${d.wantedPx()}px`);
    });
  }, []);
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
  const onLayoutChanged = useSizesThePersonSet(docked);
  return (
    <>
      <ResizablePanelGroup
        orientation="horizontal"
        className="min-h-0 flex-1"
        onLayoutChanged={onLayoutChanged}
      >
        {compact ? null : (
          <ResizablePanel
            id={leading.id}
            panelRef={leading.panelRef}
            defaultSize={leading.defaultSize}
            minSize={leading.minSize}
            maxSize={leading.maxSize}
            collapsible
            collapsedSize={leading.collapsedSize}
            // The window growing or shrinking moves the workspace's edge,
            // never the sidebar's width.
            groupResizeBehavior="preserve-pixel-size"
            onResize={leading.onResize}
          >
            {leading.content}
          </ResizablePanel>
        )}
        {compact ? null : <ResizableHandle withHandle />}
        <ResizablePanel
          id="workspace"
          defaultSize={compact ? "100%" : "60%"}
          minSize="30%"
        >
          {workspace}
        </ResizablePanel>
        {compact ? null : <ResizableHandle withHandle />}
        {compact ? null : (
          <ResizablePanel
            id={trailing.id}
            panelRef={trailing.panelRef}
            defaultSize={trailing.defaultSize}
            minSize={trailing.minSize}
            maxSize={trailing.maxSize}
            collapsible
            collapsedSize={trailing.collapsedSize}
            groupResizeBehavior="preserve-pixel-size"
            onResize={trailing.onResize}
          >
            {trailing.content}
          </ResizablePanel>
        )}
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
            <div className="min-h-0 flex-1">{drawer}</div>
          </SheetContent>
        </Sheet>
      ) : null}
    </>
  );
}
