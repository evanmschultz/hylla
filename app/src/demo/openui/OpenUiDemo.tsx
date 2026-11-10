import { type DockedSidebar, WorkspaceLayout } from "@/app/WorkspaceLayout";
import { TooltipProvider } from "@/components/ui/tooltip";
import KanbanPage from "@/features/kanban/KanbanPage";
import { createHyllaClient } from "@/lib/hylla";
import { useLinkedQuestion } from "@/lib/questionLink";
import { cn } from "@/lib/utils";
import { useChatStore } from "@/modules/ai";
import { AiMiniWindow } from "@/modules/ai/components/AiMiniWindow";
import type { FileExplorerHandle } from "@/modules/explorer";
import { Header } from "@/modules/header";
import { PhoneNav } from "@/modules/phoneNav";
import {
  type PhoneDrawerControl,
  usePhoneDrawer,
} from "@/modules/phoneNav/usePhoneDrawer";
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
import { labelFor, type Tab } from "@/modules/tabs";
import { ThemeProvider, useTheme } from "@/modules/theme";
import { DashboardSquare01Icon } from "@hugeicons/core-free-icons";
import {
  type CSSProperties,
  type ReactNode,
  type RefObject,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { createPortal } from "react-dom";
import type { PanelImperativeHandle } from "react-resizable-panels";
import { AppletsPanel, StandaloneApplet } from "./Applets";
import { BoardSettings } from "./BoardSettings";
import {
  DEMO_APPLETS,
  LINKED_CARD,
  pathTo,
  projectOf,
  STANDALONE_APPLET,
  WORLDS,
} from "./fixture";
import { seedHelper } from "./helper";
import { showLinks, showSelection } from "./ipc";
import { clearKept, type Kept, startOf, writeKept } from "./kept";
import { noticeNow, raiseNotice, subscribeNotice } from "./notice";
import { OpenUiIntent } from "./OpenUiIntent";
import { ProjectPicker } from "./ProjectPicker";
import { PANEL_NAME, type Panel, type Scene, title } from "./scene";

/**
 * DEMO ONLY. The current app's own Header, tab strip, Spaces list, sidebar
 * rail and panels, drawer, bottom bar, Board, status bar and helper window,
 * mounted on synthetic data. What the demo adds is drawn in their style: a
 * project picker whose list is a tree, an Applets section, a board setting
 * for links between projects' cards, and a standalone applet. No call leaves
 * the page (`ipc.ts`). A control acts on this demo state, or says through the
 * notice that it has nothing behind it.
 */

/** What the demo opens over a project's own tabs, belonging to no project. */
type Extra = "applet" | "intent";

const EXTRA_TAB: Record<Extra, number> = { applet: 99, intent: 98 };
const EXTRA_TITLE: Record<Extra, string> = {
  applet: STANDALONE_APPLET.name,
  intent: "OpenUI intent",
};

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

/** Larger sidebar text, as a helper's appearance change could set for one person. */
const BIGGER_SIDEBAR = {
  "--fs-body": "0.9375rem",
  "--fs-label": "0.9375rem",
  "--fs-small": "0.875rem",
  "--lh-body": "1.375rem",
  "--lh-label": "1.375rem",
} as CSSProperties;

const say = (what: string) => () => raiseNotice(what);

const NEXT_MODE = { system: "light", light: "dark", dark: "system" } as const;

/** Over everything, and put in place only when raised: a modal open at that moment must not hide it. */
function DemoNotice() {
  const said = useSyncExternalStore(subscribeNotice, noticeNow);
  if (said === null) return null;
  return createPortal(
    <div className="pointer-events-none fixed inset-x-0 bottom-16 z-[200] flex justify-center px-3">
      <p
        role="status"
        className="rounded-md border border-border bg-popover px-3 py-1.5 text-body text-popover-foreground shadow-lg"
      >
        {said}
      </p>
    </div>,
    document.body,
  );
}

function DemoLabel({
  scene,
  where,
  says,
  touch,
  spacesButton,
  onSpaces,
  helperOpen,
  onHelper,
  front,
  onExtra,
  onReset,
}: {
  scene: Scene;
  /** The live path and panel. */
  where: string;
  /** The shot's own sentence, only while the page is still that shot. */
  says: string | undefined;
  touch: boolean;
  spacesButton: RefObject<HTMLButtonElement | null>;
  onSpaces: () => void;
  helperOpen: boolean;
  onHelper: () => void;
  front: Extra | null;
  onExtra: (extra: Extra) => void;
  onReset: () => void;
}) {
  const { mode, setMode } = useTheme();
  const [notFinalOpen, setNotFinalOpen] = useState(false);
  const control = cn(
    "rounded-sm border border-primary-foreground/40 px-1.5 text-small outline-none hover:bg-primary-foreground/10 focus-visible:ring-2 focus-visible:ring-primary-foreground aria-pressed:bg-primary-foreground/20",
    touch ? "min-h-(--touch-target)" : "min-h-6",
  );
  return (
    <div
      data-demo-label
      data-shot-says={says}
      className="shrink-0 bg-primary px-3 py-0.5 text-primary-foreground"
    >
      <p className="text-small font-bold">{title(scene)}</p>
      <p className="text-small">{where}</p>
      <div className="flex flex-wrap gap-1 py-0.5">
        <button
          ref={spacesButton}
          type="button"
          className={control}
          onClick={onSpaces}
        >
          Spaces
        </button>
        <button
          type="button"
          className={control}
          aria-pressed={helperOpen}
          onClick={onHelper}
        >
          Helper
        </button>
        <button
          type="button"
          className={control}
          aria-label="Standalone applet"
          aria-pressed={front === "applet"}
          onClick={() => onExtra("applet")}
        >
          Applet
        </button>
        <button
          type="button"
          className={control}
          aria-pressed={front === "intent"}
          onClick={() => onExtra("intent")}
        >
          OpenUI intent
        </button>
        <button
          type="button"
          className={control}
          onClick={() => setMode(NEXT_MODE[mode])}
        >
          Theme: {mode}
        </button>
        <button type="button" className={control} onClick={onReset}>
          Reset demo
        </button>
        <button
          type="button"
          className={control}
          aria-expanded={notFinalOpen}
          onClick={() => setNotFinalOpen((open) => !open)}
        >
          Not final
        </button>
      </div>
      {notFinalOpen ? (
        <p className="text-small">
          Popovers, dropdown menus and the helper’s corner are not final.
        </p>
      ) : null}
    </div>
  );
}

/** What a tab with no real view here shows, in its place, so choosing it is seen. */
function TabStandIn({ tab }: { tab: Tab }) {
  return (
    <section
      aria-label={labelFor(tab)}
      className="flex h-full min-h-0 flex-col items-center justify-center gap-1 bg-background p-6 text-center"
    >
      <h2 className="text-section text-foreground">{labelFor(tab)}</h2>
      <p className="max-w-sm text-body text-muted-foreground">
        {tab.kind === "terminal"
          ? "DEMO: a terminal would run here. No shell runs on this page."
          : "DEMO: this file would show here. No file is read on this page."}
      </p>
    </section>
  );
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
    maxSize: "30rem",
    collapsedSize: collapsed,
    onResize: () => {},
    onSizedByPerson: () => {},
    wantedPx: () => px,
    openByPerson: () => px > collapsed,
    content,
  };
}

/**
 * One selected branch's whole working place. Keyed by the selection above, so a
 * branch switch re-reads everything: two branches share a root, and the file
 * tree and source control re-read only when the root moves.
 */
function Workbench({
  scene,
  touch,
  selection,
  panel,
  onPanel,
  pinned,
  onPin,
  onUnpin,
  linksAllowed,
  onLinksAllowed,
  picker,
  settingsOpen,
  onSettingsOpen,
  spacesOpen,
  onSpacesOpen,
  returnSpacesFocus,
  drawerOpen,
  onDrawerOpen,
  phoneDrawer,
  extras,
  front,
  onFront,
  onOpenExtra,
  onCloseExtra,
}: {
  scene: Scene;
  touch: boolean;
  selection: string;
  panel: Panel;
  onPanel: (panel: Panel) => void;
  pinned: string[];
  onPin: (appletId: string) => void;
  onUnpin: (appletId: string) => void;
  linksAllowed: boolean;
  onLinksAllowed: (allowed: boolean) => void;
  picker: ReactNode;
  settingsOpen: boolean;
  onSettingsOpen: (open: boolean) => void;
  spacesOpen: boolean;
  onSpacesOpen: (open: boolean) => void;
  returnSpacesFocus: () => void;
  drawerOpen: boolean;
  onDrawerOpen: (open: boolean) => void;
  phoneDrawer: PhoneDrawerControl;
  extras: Extra[];
  front: Extra | null;
  onFront: (extra: Extra | null) => void;
  onOpenExtra: (extra: Extra) => void;
  onCloseExtra: (extra: Extra) => void;
}) {
  const { shot } = scene;
  const project = projectOf(selection);
  const world = WORLDS[project.id];
  if (!world) throw new Error(`DEMO: no world for ${project.id}`);

  // Before paint, so the first picture of a project shows its own Spaces.
  useLayoutEffect(() => {
    useSpaces.getState().hydrate(world.spaces, world.activeSpace);
  }, [world]);
  const activeSpace = useSpaces((s) => s.activeId);

  const [activeId, setActiveId] = useState(world.boardTab);
  const [closed, setClosed] = useState<number[]>([]);
  const worldTabs = world.tabs.filter((t) => !closed.includes(t.id));
  const extraTabs: Tab[] = extras.map((extra) => ({
    id: EXTRA_TAB[extra],
    spaceId: activeSpace ?? world.activeSpace,
    kind: "preview",
    title: EXTRA_TITLE[extra],
    url: "",
  }));
  const tabs: Tab[] = [...worldTabs, ...extraTabs];
  const spaceTabs = tabs.filter((t) => t.spaceId === activeSpace);
  const extraOf = (id: number) =>
    extras.find((extra) => EXTRA_TAB[extra] === id) ?? null;

  const inSpace = worldTabs.filter((t) => t.spaceId === activeSpace);
  const boardTab = world.tabs.find((t) => t.id === world.boardTab);
  const current =
    inSpace.find((t) => t.id === activeId) ?? inSpace[0] ?? boardTab;
  const shownId = front ? EXTRA_TAB[front] : (current?.id ?? world.boardTab);

  const selectTab = (id: number) => {
    const extra = extraOf(id);
    if (extra) {
      onFront(extra);
      return;
    }
    onFront(null);
    setActiveId(id);
    const space = world.tabs.find((t) => t.id === id)?.spaceId;
    if (space && space !== activeSpace) useSpaces.getState().setActive(space);
  };
  const closeTab = (id: number) => {
    const extra = extraOf(id);
    if (extra) {
      onCloseExtra(extra);
      return;
    }
    if (id === world.boardTab) {
      raiseNotice("Closing the board");
      return;
    }
    setClosed((was) => [...was, id]);
    if (id === activeId) setActiveId(world.boardTab);
  };

  const explorerRef = useRef<FileExplorerHandle | null>(null);
  const sourceControl = useSourceControl(project.root);
  // A reader holds its board per client, so a page reads through its own and
  // never starts from another project's board.
  const [client] = useState(() =>
    createHyllaClient({ transport: { kind: "tauri" } }),
  );

  const ctx: SidebarPanelContext = {
    explorerRef,
    explorerRoot: project.root,
    explorerGitDecorations: true,
    explorerActiveFilePath: null,
    sourceControl,
    onOpenFile: say("Opening a file"),
    // These two follow a change the desktop was asked for, and that says so.
    onPathRenamed: () => {},
    onPathDeleted: () => {},
    onRevealInTerminal: say("Showing a file in a terminal"),
    onAttachFileToAgent: say("Attaching a file to an agent"),
    onOpenDiff: say("Opening a diff"),
    onOpenGitGraph: say("The commit graph"),
    onNavigateToPath: say("Going to a worktree"),
    terminals: {
      tabs,
      activeId: shownId,
      onPick: selectTab,
      onNew: say("A new terminal"),
      shells: NO_SHELLS,
    },
    featurePanel: () => null,
  };

  const openApplet = (appletId: string) => {
    if (appletId === STANDALONE_APPLET.id) {
      onOpenExtra("applet");
      return;
    }
    const name = DEMO_APPLETS.find((a) => a.id === appletId)?.name ?? appletId;
    raiseNotice(`Opening ${name}`);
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
        <AppletsPanel
          project={project.name}
          pinned={pinned}
          openApplet={front === "applet" ? STANDALONE_APPLET.id : null}
          onOpen={openApplet}
          onPin={onPin}
          onUnpin={onUnpin}
        />
      ),
    },
  ];

  let workspace: ReactNode;
  if (front === "intent") {
    workspace = <OpenUiIntent />;
  } else if (front === "applet") {
    workspace = (
      <StandaloneApplet
        project={project.name}
        pinned={pinned.includes(STANDALONE_APPLET.id)}
        onPin={() => onPin(STANDALONE_APPLET.id)}
      />
    );
  } else if (current && current.kind !== "kanban") {
    workspace = <TabStandIn tab={current} />;
  } else {
    workspace = (
      <div className="h-full min-h-0 overflow-hidden">
        <KanbanPage
          client={client}
          actions={
            <BoardSettings
              project={project.name}
              holdsLink={project.id === "hylla-mobile"}
              open={settingsOpen}
              onOpenChange={onSettingsOpen}
              allowed={linksAllowed}
              onAllowedChange={onLinksAllowed}
            />
          }
        />
      </div>
    );
  }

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
          onSelectView={(view) => onPanel(view as Panel)}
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
      onUnfold={say("The second sidebar")}
    />,
  );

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
      onOpenChange={onSpacesOpen}
      tabs={tabs}
      onNewSpace={say("A new space")}
      onDeleteSpace={say("Deleting a space")}
      onNewTabInSpace={say("A new tab")}
      onJumpTab={(id) => {
        selectTab(id);
        onSpacesOpen(false);
      }}
      onCloseTab={closeTab}
      onMoveTabToSpace={say("Moving a tab")}
      onReorderTab={say("Moving a tab")}
      onReorderSpaces={say("Moving a space")}
    />
  );

  const searchRef = useRef(null);

  if (touch) {
    return (
      <div className="relative flex h-full min-h-0 flex-col">
        {/* Where the Spaces list hangs: the phone's bar has no place for it,
            and the label's row holds the control that opens it. */}
        <div className="absolute top-0 right-2">
          {spaceSwitcher({
            triggerHidden: true,
            returnFocus: returnSpacesFocus,
          })}
        </div>
        <main className="flex min-h-0 flex-1 flex-col">
          <WorkspaceLayout
            compact
            drawerOpen={drawerOpen}
            onDrawerOpenChange={onDrawerOpen}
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
                    onSelectView={(view) => onPanel(view as Panel)}
                  />
                </div>
              </div>
            }
            workspace={workspace}
          />
        </main>
        <PhoneNav
          tabs={tabs}
          activeId={shownId}
          openFeature={(kind) => {
            if (kind === "kanban") selectTab(world.boardTab);
            else raiseNotice("The graph");
          }}
          drawer={phoneDrawer}
          terminals={{
            terminals: tabs.filter((t) => t.kind === "terminal"),
            activeId: shownId,
            onPick: selectTab,
            onNew: say("A new terminal"),
            desktop: null,
            shells: NO_SHELLS,
          }}
        />
      </div>
    );
  }

  return (
    <>
      <Header
        tabs={spaceTabs}
        activeId={shownId}
        onSelect={selectTab}
        onNew={say("A new terminal")}
        onNewBlock={say("A new block")}
        onNewPrivate={say("A new private tab")}
        onNewPreview={say("A new preview")}
        onNewEditor={say("A new editor")}
        onNewGitGraph={say("The commit graph")}
        onClose={closeTab}
        onPin={say("Pinning a tab")}
        onRename={say("Renaming a tab")}
        onSetLaunch={say("A launch command")}
        onReorder={say("Moving a tab")}
        onOverrideLanguage={say("Choosing a language")}
        onToggleSidebar={say("Folding the sidebar")}
        onOpenCommandPalette={say("The command palette")}
        onOpenGraph={say("The graph")}
        onOpenSettings={say("Settings")}
        onOpenSpaces={() => onSpacesOpen(true)}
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
        onCd={say("Changing folder")}
        onWorkspaceChange={say("Changing workspace")}
        onOpenMini={() => useChatStore.getState().openMini()}
        hasComposer={false}
        privateActive={false}
      />
    </>
  );
}

/** All of one run of the page; Reset demo starts another by its key. */
function Stage({ scene, onReset }: { scene: Scene; onReset: () => void }) {
  const { shot } = scene;
  const touch = scene.device !== "desktop";
  const [kept, setKept] = useState(() => startOf(scene));
  const change = (next: (was: Kept) => Partial<Kept>) =>
    setKept((was) => ({ ...was, ...next(was) }));
  const [pickerOpen, setPickerOpen] = useState(shot.pickerOpen ?? false);
  const [spacesOpen, setSpacesOpen] = useState(shot.spacesOpen ?? false);
  const [drawerOpen, setDrawerOpen] = useState(shot.drawerOpen ?? false);
  const [settingsOpen, setSettingsOpen] = useState(
    shot.boardSettingsOpen ?? false,
  );
  const startExtra: Extra | null = shot.applet
    ? "applet"
    : shot.intent
      ? "intent"
      : null;
  const [extras, setExtras] = useState<Extra[]>(startExtra ? [startExtra] : []);
  const [front, setFront] = useState(startExtra);

  // Saved on a person's act only, so opening a shot never overwrites what a
  // page with no query would bring back.
  const [startedAs] = useState(kept);
  const saved = useRef(kept);
  useEffect(() => {
    if (saved.current === kept) return;
    saved.current = kept;
    writeKept(kept);
  }, [kept]);

  const { selection, panel, pins, links } = kept;
  const project = projectOf(selection);
  const linksAllowed = links[project.id] === true;

  // Set while rendering, so this page leaves before its board sees the ask: a
  // board holding the named card's stub would open that and settle the ask.
  const linked = useLinkedQuestion();
  if (
    linksAllowed &&
    linked?.id === LINKED_CARD.id &&
    project.id !== projectOf(LINKED_CARD.home).id
  ) {
    change(() => ({ selection: LINKED_CARD.home }));
  }

  // While rendering: the panels below read as they mount, before any effect
  // of this component could run.
  showSelection(selection);
  showLinks(links);

  const miniOpen = useChatStore((s) => s.mini.open);
  const panelOpen = useChatStore((s) => s.panelOpen);
  // The helper window is the current one; its conversation is seeded.
  useEffect(() => {
    useChatStore.setState({ mini: { open: shot.helperOpen ?? false } });
  }, [shot.helperOpen]);
  // The launcher opens the helper window, not the full side panel.
  useEffect(() => {
    if (!panelOpen) return;
    useChatStore.setState({ panelOpen: false, mini: { open: true } });
  }, [panelOpen]);

  const phoneDrawer = usePhoneDrawer(drawerOpen, setDrawerOpen);
  useEffect(() => {
    if (shot.drawerOpen) phoneDrawer.pick(shot.panel);
  }, [shot.drawerOpen, shot.panel, phoneDrawer.pick]);

  const openExtra = (extra: Extra) => {
    setExtras((was) => (was.includes(extra) ? was : [...was, extra]));
    setFront(extra);
  };
  const closeExtra = (extra: Extra) => {
    setExtras((was) => was.filter((e) => e !== extra));
    setFront((was) => (was === extra ? null : was));
  };

  const spacesButton = useRef<HTMLButtonElement | null>(null);
  const label = (
    <DemoLabel
      scene={scene}
      where={`${pathTo(selection)
        .map((n) => n.name)
        .join(" › ")} · ${
        PANEL_NAME[phoneDrawer.showing === "terminals" ? "terminals" : panel]
      }`}
      says={scene.named && kept === startedAs ? shot.says : undefined}
      touch={touch}
      spacesButton={spacesButton}
      onSpaces={() => setSpacesOpen(true)}
      helperOpen={miniOpen}
      onHelper={() => useChatStore.getState().toggleMini()}
      front={front}
      onExtra={(extra) =>
        front === extra ? closeExtra(extra) : openExtra(extra)
      }
      onReset={onReset}
    />
  );

  const workbench = (
    <Workbench
      key={selection}
      scene={scene}
      touch={touch}
      selection={selection}
      panel={panel}
      onPanel={(next) => change(() => ({ panel: next }))}
      pinned={pins[project.id] ?? []}
      onPin={(id) =>
        change((was) => ({
          pins: {
            ...was.pins,
            [project.id]: [...new Set([...(was.pins[project.id] ?? []), id])],
          },
        }))
      }
      onUnpin={(id) =>
        change((was) => ({
          pins: {
            ...was.pins,
            [project.id]: (was.pins[project.id] ?? []).filter((p) => p !== id),
          },
        }))
      }
      linksAllowed={linksAllowed}
      onLinksAllowed={(on) =>
        change((was) => ({ links: { ...was.links, [project.id]: on } }))
      }
      picker={
        <ProjectPicker
          selected={selection}
          onSelect={(id) => change(() => ({ selection: id }))}
          open={pickerOpen}
          onOpenChange={setPickerOpen}
          // Remade with each selection, so what holds it stays unfolded.
          initiallyOpen={[
            "hylla",
            "hylla-mobile",
            ...pathTo(selection).map((n) => n.id),
          ]}
          touch={touch}
        />
      }
      settingsOpen={settingsOpen}
      onSettingsOpen={setSettingsOpen}
      spacesOpen={spacesOpen}
      onSpacesOpen={setSpacesOpen}
      returnSpacesFocus={() => spacesButton.current?.focus()}
      drawerOpen={drawerOpen}
      onDrawerOpen={setDrawerOpen}
      phoneDrawer={phoneDrawer}
      extras={extras}
      front={front}
      onFront={setFront}
      onOpenExtra={openExtra}
      onCloseExtra={closeExtra}
    />
  );

  const helper = miniOpen ? <AiMiniWindow state="open" /> : null;

  if (touch) {
    const key = `${scene.device}-${scene.orient}`;
    const top = (SAFE[key] ?? [0])[0];
    return (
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
          {label}
        </div>
        <div
          data-phone-frame
          data-demo-ready
          className="fixed inset-0 flex flex-col overflow-hidden bg-background pt-[var(--safe-top)] pr-[var(--safe-right)] pb-[var(--safe-bottom)] pl-[var(--safe-left)] text-foreground"
        >
          {workbench}
        </div>
        {helper}
      </div>
    );
  }

  return (
    <div
      data-demo-ready
      className="relative flex h-dvh flex-col overflow-hidden bg-background text-foreground"
    >
      {label}
      {workbench}
      {helper}
    </div>
  );
}

/** A child of the theme's provider, since Reset demo sets the mode too. */
function DemoPage({ scene }: { scene: Scene }) {
  const { setMode } = useTheme();
  const [run, setRun] = useState(0);
  const reset = () => {
    // The mode first: setting it writes keys the clearing then takes away.
    setMode("system");
    clearKept();
    seedHelper();
    useChatStore.setState({ panelOpen: false });
    setRun((was) => was + 1);
  };
  return (
    <>
      <Stage key={run} scene={scene} onReset={reset} />
      <DemoNotice />
    </>
  );
}

export function OpenUiDemo({ scene }: { scene: Scene }) {
  return (
    <ThemeProvider>
      <TooltipProvider>
        <DemoPage scene={scene} />
      </TooltipProvider>
    </ThemeProvider>
  );
}
