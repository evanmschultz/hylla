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
  useState,
  useSyncExternalStore,
} from "react";
import type { PanelImperativeHandle, PanelSize } from "react-resizable-panels";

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

type DockedSidebar = {
  panelRef: RefObject<PanelImperativeHandle | null>;
  defaultSize: string;
  minSize: string;
  maxSize: string;
  onResize: (size: PanelSize) => void;
};

type Props = {
  compact: boolean;
  drawerOpen: boolean;
  onDrawerOpenChange: (open: boolean) => void;
  docked: DockedSidebar;
  sidebar: ReactNode;
  workspace: ReactNode;
};

/**
 * The group stays mounted in both layouts and the workspace panel keeps its
 * slot, so rotating across the breakpoint never remounts terminals or editors.
 */
export function WorkspaceLayout({
  compact,
  drawerOpen,
  onDrawerOpenChange,
  docked,
  sidebar,
  workspace,
}: Props) {
  return (
    <>
      <ResizablePanelGroup orientation="horizontal" className="min-h-0 flex-1">
        {compact ? null : (
          <ResizablePanel
            id="sidebar"
            panelRef={docked.panelRef}
            defaultSize={docked.defaultSize}
            minSize={docked.minSize}
            maxSize={docked.maxSize}
            collapsible
            collapsedSize={0}
            onResize={docked.onResize}
          >
            {sidebar}
          </ResizablePanel>
        )}
        {compact ? null : <ResizableHandle withHandle />}
        <ResizablePanel
          id="workspace"
          defaultSize={compact ? "100%" : "78%"}
          minSize="30%"
        >
          {workspace}
        </ResizablePanel>
      </ResizablePanelGroup>
      {compact ? (
        <Sheet open={drawerOpen} onOpenChange={onDrawerOpenChange}>
          <SheetContent
            side="left"
            showCloseButton={false}
            aria-describedby={undefined}
            className="w-[85%] max-w-sm gap-0 pt-[env(safe-area-inset-top)] pb-[env(safe-area-inset-bottom)] pl-[env(safe-area-inset-left)]"
          >
            <SheetTitle className="sr-only">Sidebar</SheetTitle>
            <div className="min-h-0 flex-1">{sidebar}</div>
          </SheetContent>
        </Sheet>
      ) : null}
    </>
  );
}
