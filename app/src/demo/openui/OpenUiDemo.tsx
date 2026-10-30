import { type DockedSidebar, WorkspaceLayout } from "@/app/WorkspaceLayout";
import { TooltipProvider } from "@/components/ui/tooltip";
import KanbanPage from "@/features/kanban/KanbanPage";
import { createHyllaClient } from "@/lib/hylla";
import { useChatStore } from "@/modules/ai";
import { AiMiniWindow } from "@/modules/ai/components/AiMiniWindow";
import type { FileExplorerHandle } from "@/modules/explorer";
import { Header } from "@/modules/header";
import { PhoneNav } from "@/modules/phoneNav";
import { usePhoneDrawer } from "@/modules/phoneNav/usePhoneDrawer";
import { PhoneDrawer } from "@/modules/sidebar/PhoneDrawer";
import {
  type HyllaSidebarPanel,
  SIDEBAR_PANELS,
  type SidebarPanelContext,
} from "@/modules/sidebar/panels";
import { SidebarDock } from "@/modules/sidebar/SidebarDock";
import { useSourceControl } from "@/modules/source-control";
import { SpaceSwitcher } from "@/modules/spaces";
import { useSpaces } from "@/modules/spaces/lib/useSpaces";
import { StatusBar } from "@/modules/statusbar";
import type { Tab } from "@/modules/tabs";
import { ThemeProvider } from "@/modules/theme";
import { DashboardSquare01Icon } from "@hugeicons/core-free-icons";
import {
  type CSSProperties,
  type ReactNode,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import type { PanelImperativeHandle } from "react-resizable-panels";
import { AppletsPanel, StandaloneApplet } from "./Applets";
import { BoardSettings } from "./BoardSettings";
import { projectOf, STANDALONE_APPLET, WORLDS } from "./fixture";
import { showSelection } from "./ipc";
import { OpenUiIntent } from "./OpenUiIntent";
import { ProjectPicker } from "./ProjectPicker";
import { type Scene, title } from "./scene";

/**
 * DEMO ONLY. The current app's own Header, tab strip, Spaces list, sidebar
 * rail and panels, drawer, bottom bar, Board, status bar and helper window,
 * mounted on synthetic data. What the demo adds is drawn in their style: a
 * project picker whose list is a tree, an Applets section, a board setting
 * for links between projects' cards, and a standalone applet. No call leaves
 * the page (`ipc.ts`).
 */

const APPLET_TAB = 99;
const NO_SHELLS = {
  of: () => null,
  subscribe: () => () => {},
};

/**
 * Simulated safe areas for the named devices; a browser viewport has none.
 * Set on the page's root, as the phone's frame sets them, so the drawer's
 * sheet, which draws outside this tree, keeps clear of them too.
 */
export const SAFE: Record<string, [number, number, number, number]> = {
  "iphone-portrait": [62, 0, 34, 0],
  "ipad-portrait": [24, 0, 20, 0],
  "ipad-compact": [24, 0, 20, 0],
};

/** Larger sidebar text: what the helper's appearance change set, for one person. */
const BIGGER_SIDEBAR = {
  "--fs-body": "0.9375rem",
  "--fs-label": "0.9375rem",
  "--fs-small": "0.875rem",
  "--lh-body": "1.375rem",
  "--lh-label": "1.375rem",
} as CSSProperties;

function DemoLabel({ scene }: { scene: Scene }) {
  return (
    <div
      data-demo-label
      className="shrink-0 bg-[oklch(0.75_0.17_70)] px-3 py-0.5 text-black"
    >
      <p className="text-label font-bold">{title(scene)}</p>
      <p className="text-small">
        {scene.shot.says} · synthetic data, browser viewport, not native
      </p>
    </div>
  );
}

function useProjectWorld(selection: string) {
  const project = projectOf(selection);
  const world = WORLDS[project.id];
  if (!world) throw new Error(`DEMO: no world for ${project.id}`);
  // Each project holds its own Spaces: selecting it shows them, nothing more.
  useMemo(() => {
    useSpaces.getState().hydrate(world.spaces, world.activeSpace);
  }, [world]);
  return { project, world };
}

function dock(
  id: string,
  panelRef: React.RefObject<PanelImperativeHandle | null>,
  px: number,
  collapsed: number,
  content: ReactNode,
): DockedSidebar {
  return {
    id,
    panelRef,
    defaultSize: `${px}px`,
    minPx: 220,
    maxSize: "480px",
    collapsedSize: collapsed,
    onResize: () => {},
    onSizedByPerson: () => {},
    wantedPx: () => px,
    openByPerson: () => px > collapsed,
    content,
  };
}

export function OpenUiDemo({ scene }: { scene: Scene }) {
  const { shot } = scene;
  const touch = scene.device !== "desktop";
  const [selection, setSelection] = useState(shot.selection);
  const [pickerOpen, setPickerOpen] = useState(shot.pickerOpen ?? false);
  const [spacesOpen, setSpacesOpen] = useState(shot.spacesOpen ?? false);
  const [panel, setPanel] = useState<string>(shot.panel);
  const [drawerOpen, setDrawerOpen] = useState(shot.drawerOpen ?? false);
  const [settingsOpen, setSettingsOpen] = useState(
    shot.boardSettingsOpen ?? false,
  );
  const [linksAllowed, setLinksAllowed] = useState(shot.linksAllowed ?? false);
  showSelection(selection);
  const { project, world } = useProjectWorld(selection);
  const activeSpace = useSpaces((s) => s.activeId);

  const tabs: Tab[] = useMemo(
    () =>
      shot.applet
        ? [
            ...world.tabs,
            {
              id: APPLET_TAB,
              spaceId: world.activeSpace,
              kind: "preview",
              title: STANDALONE_APPLET.name,
              url: "",
            },
          ]
        : world.tabs,
    [world, shot.applet],
  );
  const [activeId, setActiveId] = useState(
    shot.applet ? APPLET_TAB : world.boardTab,
  );
  const spaceTabs = tabs.filter((t) => t.spaceId === activeSpace);

  const explorerRef = useRef<FileExplorerHandle | null>(null);
  const sourceControl = useSourceControl(project.root);
  const client = useMemo(
    () => createHyllaClient({ transport: { kind: "tauri" } }),
    [],
  );

  const ctx: SidebarPanelContext = {
    explorerRef,
    explorerRoot: project.root,
    explorerGitDecorations: true,
    explorerActiveFilePath: null,
    sourceControl,
    onOpenFile: () => {},
    onPathRenamed: () => {},
    onPathDeleted: () => {},
    onRevealInTerminal: () => {},
    onAttachFileToAgent: () => {},
    onOpenDiff: () => {},
    onOpenGitGraph: () => {},
    onNavigateToPath: () => {},
    terminals: {
      tabs,
      activeId,
      onPick: setActiveId,
      onNew: () => {},
      shells: NO_SHELLS,
    },
    featurePanel: () => null,
  };

  // The current Files, Source Control and Terminals panels, then the
  // project's Applets: every one of them the selected project's own.
  const panels: HyllaSidebarPanel[] = [
    ...SIDEBAR_PANELS.filter((p) => p.group === "primary"),
    {
      id: "applets",
      label: "Applets",
      icon: DashboardSquare01Icon,
      group: "primary",
      render: () => (
        <AppletsPanel project={project.name} pinned={shot.pinned ?? false} />
      ),
    },
  ];

  // The helper window is the current one; its conversation is seeded.
  useEffect(() => {
    useChatStore.setState({ mini: { open: shot.helperOpen ?? false } });
  }, [shot.helperOpen]);
  const miniOpen = useChatStore((s) => s.mini.open);
  const panelOpen = useChatStore((s) => s.panelOpen);
  // The launcher opens the helper window, not the full side panel.
  useEffect(() => {
    if (!panelOpen) return;
    useChatStore.setState({ panelOpen: false, mini: { open: true } });
  }, [panelOpen]);

  const picker = (
    <ProjectPicker
      selected={selection}
      onSelect={setSelection}
      open={pickerOpen}
      onOpenChange={setPickerOpen}
      initiallyOpen={["hylla", "hylla-mobile"]}
      touch={touch}
    />
  );

  const workspace = shot.intent ? (
    <OpenUiIntent />
  ) : shot.applet ? (
    <StandaloneApplet project={project.name} pinned={shot.pinned ?? false} />
  ) : (
    <div className="h-full min-h-0 overflow-hidden">
      <KanbanPage
        key={project.id}
        client={client}
        actions={
          <BoardSettings
            project={project.name}
            open={settingsOpen}
            onOpenChange={setSettingsOpen}
            allowed={linksAllowed}
            onAllowedChange={setLinksAllowed}
          />
        }
      />
    </div>
  );

  const primaryRef = useRef<PanelImperativeHandle | null>(null);
  const secondaryRef = useRef<PanelImperativeHandle | null>(null);
  const primary = dock(
    "sidebar-primary",
    primaryRef,
    280,
    0,
    <div
      className="flex h-full min-h-0 flex-col border-r border-border/60 bg-card"
      style={shot.appearance ? BIGGER_SIDEBAR : undefined}
    >
      {picker}
      <div className="min-h-0 flex-1 [&>aside]:border-r-0">
        <SidebarDock
          label="Workspace"
          side="left"
          panels={panels}
          ctx={ctx}
          activeView={panel}
          onSelectView={setPanel}
        />
      </div>
    </div>,
  );
  const secondary = dock(
    "sidebar-secondary",
    secondaryRef,
    28,
    28,
    <SidebarDock
      label="Hylla"
      side="right"
      panels={[]}
      ctx={ctx}
      activeView={null}
      onSelectView={() => {}}
      folded
    />,
  );

  const phoneDrawer = usePhoneDrawer(drawerOpen, setDrawerOpen);
  useEffect(() => {
    if (shot.drawerOpen) phoneDrawer.pick(shot.panel);
  }, [shot.drawerOpen, shot.panel, phoneDrawer.pick]);

  const spaceSwitcher = (slot: {
    triggerHidden: boolean;
    returnFocus?: () => void;
    compact?: boolean;
  }) => (
    <SpaceSwitcher
      triggerHidden={slot.triggerHidden}
      returnFocus={slot.returnFocus}
      compact={slot.compact}
      open={spacesOpen}
      onOpenChange={setSpacesOpen}
      tabs={tabs}
      onNewSpace={() => {}}
      onDeleteSpace={() => {}}
      onNewTabInSpace={() => {}}
      onJumpTab={setActiveId}
      onCloseTab={() => {}}
      onMoveTabToSpace={() => {}}
      onReorderTab={() => {}}
      onReorderSpaces={() => {}}
    />
  );

  const searchRef = useRef(null);

  if (touch) {
    const key = `${scene.device}-${scene.orient}`;
    const top = (SAFE[key] ?? [0])[0];
    return (
      <ThemeProvider>
        <TooltipProvider>
          <div className="contents">
            {/* The label sits in the simulated status-bar inset, above the
                drawer, so it covers none of the app. */}
            <div
              ref={(el) => {
                if (!el) return;
                // A label taller than the inset would cover the app's top
                // row, so the inset grows to the label's height instead.
                const grow = () =>
                  document.documentElement.style.setProperty(
                    "--safe-top",
                    `${Math.max(top, el.offsetHeight)}px`,
                  );
                grow();
                const watch = new ResizeObserver(grow);
                watch.observe(el);
                return () => watch.disconnect();
              }}
              className="fixed inset-x-0 top-0 z-[100] flex flex-col justify-end"
              style={{ minHeight: top }}
            >
              <DemoLabel scene={scene} />
            </div>
            <div
              data-phone-frame
              data-demo-ready
              className="fixed inset-0 flex flex-col overflow-hidden bg-background pt-[var(--safe-top)] pr-[var(--safe-right)] pb-[var(--safe-bottom)] pl-[var(--safe-left)] text-foreground"
            >
              <div className="relative flex h-full min-h-0 flex-col">
                <main className="flex min-h-0 flex-1 flex-col">
                  <WorkspaceLayout
                    compact
                    drawerOpen={drawerOpen}
                    onDrawerOpenChange={setDrawerOpen}
                    docked={[primary, secondary]}
                    drawer={
                      <div className="flex h-full min-h-0 flex-col">
                        {picker}
                        <div className="min-h-0 flex-1">
                          <PhoneDrawer
                            primary={{ panels, activeView: panel }}
                            secondary={{ panels: [], activeView: null }}
                            ctx={ctx}
                            pick={phoneDrawer.view}
                            onPick={phoneDrawer.pick}
                            onSelectView={setPanel}
                          />
                        </div>
                      </div>
                    }
                    workspace={workspace}
                  />
                </main>
                <PhoneNav
                  tabs={tabs}
                  activeId={activeId}
                  openFeature={() => {}}
                  drawer={phoneDrawer}
                  terminals={{
                    terminals: tabs.filter((t) => t.kind === "terminal"),
                    activeId,
                    onPick: setActiveId,
                    onNew: () => {},
                    desktop: null,
                    shells: NO_SHELLS,
                  }}
                />
              </div>
            </div>
          </div>
        </TooltipProvider>
      </ThemeProvider>
    );
  }

  return (
    <ThemeProvider>
      <TooltipProvider>
        <div
          data-demo-ready
          className="relative flex h-dvh flex-col overflow-hidden bg-background text-foreground"
        >
          <DemoLabel scene={scene} />
          <Header
            tabs={spaceTabs}
            activeId={activeId}
            onSelect={setActiveId}
            onNew={() => {}}
            onNewBlock={() => {}}
            onNewPrivate={() => {}}
            onNewPreview={() => {}}
            onNewEditor={() => {}}
            onNewGitGraph={() => {}}
            onClose={() => {}}
            onPin={() => {}}
            onRename={() => {}}
            onReorder={() => {}}
            onToggleSidebar={() => {}}
            onOpenCommandPalette={() => {}}
            onOpenGraph={() => {}}
            onOpenSettings={() => {}}
            onOpenSpaces={() => setSpacesOpen(true)}
            spaceSwitcher={spaceSwitcher}
            searchTarget={null}
            searchRef={searchRef}
          />
          <main className="flex min-h-0 flex-1 flex-col">
            <WorkspaceLayout
              compact={false}
              drawerOpen={false}
              onDrawerOpenChange={() => {}}
              docked={[primary, secondary]}
              drawer={null}
              workspace={workspace}
            />
          </main>
          <StatusBar
            cwd={project.root}
            home="/Users/demo"
            onCd={() => {}}
            onWorkspaceChange={() => {}}
            onOpenMini={() => useChatStore.getState().openMini()}
            hasComposer={false}
            privateActive={false}
          />
          {miniOpen ? <AiMiniWindow state="open" /> : null}
        </div>
      </TooltipProvider>
    </ThemeProvider>
  );
}
