import { Toaster } from "@/components/ui/sonner";
import { TooltipProvider } from "@/components/ui/tooltip";
import { useBoardNews } from "@/features/kanban/boardNews";
import { PairApproval } from "@/features/pairing/PairApproval";
import { GddTrustPrompt } from "@/features/trust/GddTrustPrompt";
import { RunWorkflowDialog } from "@/features/workflow/RunWorkflowDialog";
import { goBoardHome } from "@/lib/boardHome";
import { createHyllaClient } from "@/lib/hylla";
import { getLaunchDir } from "@/lib/launchDir";
import { useOpenProjectSync } from "@/lib/openProject";
import { useOpenBoardOnLinkedQuestion } from "@/lib/questionLink";
import { quoteShellArg } from "@/lib/shellQuote";
import { mirrorTabs, useOpenLinkedTerminal } from "@/lib/terminalLink";
import { UpdatingNotice } from "@/lib/updating/UpdatingNotice";
import { usePresence } from "@/lib/usePresence";
import { useZoom } from "@/lib/useZoom";
import { isMarkdownPath } from "@/lib/utils";
import { TABS_VIEW_NAME, VIEW_NAME } from "@/lib/viewNames";
import {
  AgentNotificationsBridge,
  NotificationBell,
  nextAttentionTarget,
} from "@/modules/agents";
import type { ElsewhereTarget } from "@/modules/agents/components/NotificationBell";
import { useAgentStore } from "@/modules/agents/store/agentStore";
import {
  AgentRunBridge,
  AiMiniWindow,
  LocalAgentNotificationsBridge,
  SelectionAskAi,
  useAiBootstrap,
  useAiLiveBridge,
  useChatStore,
  useSelectionAskAi,
} from "@/modules/ai";
import { AiComposerProvider } from "@/modules/ai/lib/composer";
import { native } from "@/modules/ai/lib/native";
import { CommandPalette, createCommandItems } from "@/modules/command-palette";
import {
  type EditorPaneHandle,
  NewEditorDialog,
  useEditorFileSync,
} from "@/modules/editor";
import { CardFileHome } from "@/modules/editor/lib/cardFileHome";
import { clearDraft, useDraftNotice } from "@/modules/editor/lib/drafts";
import type { LinkedFile } from "@/modules/editor/lib/linkedFiles";
import {
  saveActiveEditor,
  useSaveShortcut,
} from "@/modules/editor/lib/saveShortcut";
import type { FileExplorerHandle } from "@/modules/explorer";
import type { GitHistorySearchHandle } from "@/modules/git-history";
import {
  Header,
  type SearchInlineHandle,
  type SearchTarget,
  type SpaceSwitcherSlot,
} from "@/modules/header";
import { setLspNavigator } from "@/modules/lsp";
import { BellBridge } from "@/modules/notices/BellBridge";
import { NoticesBridge } from "@/modules/notices/NoticesBridge";
import {
  loadNoticeBoard,
  openNoticeOnPhone,
  openNoticeTerminal,
  openTappedTerminal,
} from "@/modules/notices/open";
import { PhoneNav, terminalsPanel, usePhoneDrawer } from "@/modules/phoneNav";
import type { PreviewPaneHandle } from "@/modules/preview";
import { openSettingsWindow } from "@/modules/settings/openSettingsWindow";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import { useApplyFonts } from "@/modules/settings/useApplyFonts";
import {
  type ShortcutHandlers,
  type ShortcutId,
  useGlobalShortcuts,
} from "@/modules/shortcuts";
import {
  FEATURE_LAUNCH,
  FEATURE_VIEW,
  FeatureLaunchPanel,
  KIND_OF_VIEW,
  PhoneDrawer,
  SIDEBAR_MAX_WIDTH,
  SIDEBAR_MIN_WIDTH,
  SIDEBAR_PANELS,
  SidebarDock,
  type SidebarPanelContext,
  sidebarFoldedByPerson,
  useSidebarLayout,
} from "@/modules/sidebar";
import {
  desktopSession,
  thisDevice,
} from "@/modules/sidebar/lib/desktopSession";
import { PhoneDrawerFoot } from "@/modules/sidebar/PhoneDrawerFoot";
import { useSourceControlContext } from "@/modules/source-control";
import {
  SpaceSwitcher,
  useSpacePersistence,
  useSpaces,
  useSpacesBoot,
} from "@/modules/spaces";
import type { ReattachDesktopSession } from "@/modules/spaces/lib/serialize";
import { StatusBar } from "@/modules/statusbar";
import {
  type FeatureKind,
  TabSwitcherHud,
  useTabSwitcher,
  useTabs,
  useWindowTitle,
  useWorkspaceCwd,
} from "@/modules/tabs";
import { sessionName, shownName } from "@/modules/tabs/lib/sessionName";
import {
  DEFAULT_SPACE_ID,
  terminalAfterClose,
} from "@/modules/tabs/lib/useTabs";
import { terminalTabCwd } from "@/modules/tabs/lib/useWorkspaceCwd";
import {
  clearFocusedTerminal,
  disposeSession,
  hasLeaf,
  leafIds,
  navigateFocusedBlocks,
  subscribePtyGone,
  type TerminalPaneHandle,
  useTerminalFileDrop,
  writeToSession,
} from "@/modules/terminal";
import { sayTabGone } from "@/modules/terminal/lib/closedHere";
import type { RemoteTarget } from "@/modules/terminal/lib/remote-bridge";
import { listedComputer } from "@/modules/terminal/lib/terminalNames";
import {
  desktopPtyForLeaf,
  ptyIdForLeaf,
  readDesktopListing,
  subscribeAnyPtyId,
} from "@/modules/terminal/lib/useTerminalSession";
import { ThemeProvider, useThemeFileEditing } from "@/modules/theme";
import { adoptFeatureTabs } from "@/modules/workbench/adoptTabs";
import {
  DisplacedView,
  KeptView,
  ViewSlot,
} from "@/modules/workbench/keepAlive";
import {
  closeView,
  DEFAULT_MAIN,
  isOpen,
  type MainViews,
  minimizeView,
  moveView,
  openView,
  resolveMain,
  restoreView,
  swapViews,
  TABS_VIEW,
} from "@/modules/workbench/mainViews";
import {
  importLegacyLayout,
  reportLoadError,
  saveMain,
  seedMain,
  workbenchBoot,
} from "@/modules/workbench/store";
import { useWorkspaceEnvStore, type WorkspaceEnv } from "@/modules/workspace";
import { SettingsSheet } from "@/settings/SettingsSheet";
import { getCurrentWindow } from "@tauri-apps/api/window";
import type { SearchAddon } from "@xterm/addon-search";
import {
  type ReactNode,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  type BoardPlace,
  focusBeforePush,
  focusToReturnTo,
  returnSteps,
} from "./boardReturn";
import { boardOnScreen } from "./boardShown";
import { CloseDialogs } from "./components/CloseDialogs";
import { FeatureSurface } from "./components/FeatureSurface";
import { MainViewsArea } from "./components/MainViews";
import { LIVE_IN_SIDEBAR, SidebarFeature } from "./components/SidebarFeature";
import { MainViewActions, SidebarViewActions } from "./components/ViewActions";
import {
  TOGGLE_BLOCK_INPUT_EVENT,
  WorkspaceInputBar,
} from "./components/WorkspaceInputBar";
import { WorkspaceSurface } from "./components/WorkspaceSurface";
import { useAppCloseGuard } from "./hooks/useAppCloseGuard";
import { usePhoneNewTerminal } from "./hooks/usePhoneNewTerminal";
import { useTabCloseGuards } from "./hooks/useTabCloseGuards";
import {
  closeClosedTerminal,
  resetTabTerminal,
  useCloseUnlistedTerminals,
  useRenameTerminalTab,
  useShellFolders,
  useTerminalNameSync,
} from "./hooks/useTerminalNames";
import {
  usePhoneStartsOnDesktop,
  usePublishKeptTabs,
  useShellsReadAgain,
  useTerminalsOpenedElsewhere,
} from "./hooks/useTerminalsElsewhere";
import {
  useActivateTerminalTarget,
  usePhoneLaunchMirror,
} from "./hooks/useTerminalTargets";
import { useWorkspaceSwitcher } from "./hooks/useWorkspaceSwitcher";
import { openCardFile as openCardFileIn } from "./openCardFile";
import { useTabTrail } from "./tabTrail";
import { PhoneTerminalName, useTerminalOnScreen } from "./terminalOnScreen";
import {
  COMPACT_QUERY,
  type DockedSidebar,
  useBothSidebarsFit,
  useCompactLayout,
  useSidebarDrawer,
  WorkspaceLayout,
} from "./WorkspaceLayout";

/** Folded secondary sidebar: a thin edge you can still click. */
const FOLDED_EDGE_WIDTH = 28;

const FEATURE_KINDS: readonly FeatureKind[] = ["graph", "kanban"];

/** The main-area view holding focus, for the view keys. */
function focusedMainView(): string | null {
  const active = document.activeElement as HTMLElement | null;
  return (
    active?.closest?.("[data-main-view]")?.getAttribute("data-main-view") ??
    null
  );
}

/** Which shell each pane runs, as the sidebar's terminal list reads it. */
const TERMINAL_SHELLS = { of: ptyIdForLeaf, subscribe: subscribeAnyPtyId };

/** Only the phone mirrors desktop sessions, so only it can bring one back. */
const REATTACH_DESKTOP_SESSION: ReattachDesktopSession | undefined =
  isPhoneBuild()
    ? (sessionId, shellPid) => ({
        ...desktopSession(thisDevice()),
        sessionId,
        shellPid,
      })
    : undefined;

export default function App() {
  const {
    tabs,
    activeId,
    setActiveId,
    allocId,
    replaceTabs,
    moveTabToSpace,
    reorderTab,
    reorderTabByGap,
    newTabInSpace,
    removeTabsForSpace,
    booted,
    markBooted,
    setActiveSpaceForNewTabs,
    newTab,
    newBlockTab,
    newAgentTab,
    newPrivateTab,
    openFileTab,
    pinTab,
    newPreviewTab,
    newMarkdownTab,
    openFeatureTab,
    attachDesktopSessionTab,
    mirrorLeafTab,
    adoptShellTab,
    setMarkdownView,
    setOverrideLanguage,
    openAiDiffTab,
    closeAiDiffTab,
    openGitDiffTab,
    openCommitHistoryTab,
    openCommitFileDiffTab,
    closeTab,
    updateTab,
    selectByIndex,
    setLeafCwd,
    setSessionTitles,
    setTabLaunch,
    setSplitSizes,
    focusPane,
    focusNextPaneInTab,
    splitActivePane,
    closePaneByLeaf,
    resetWorkspace,
  } = useTabs(getLaunchDir() ? { cwd: getLaunchDir() } : undefined);

  // Mirror `tabs` into a ref so callbacks scheduled with `setTimeout`
  // (e.g. cdInNewTab) read the latest pane state instead of a stale closure.
  const tabsRef = useRef(tabs);
  tabsRef.current = tabs;

  useTerminalNameSync(tabs, setSessionTitles, updateTab);
  // Every terminal is the desktop's, wherever it was started (DL-645 item 1,
  // DL-653 item 1): one a phone starts is a tab here at once, and on the
  // phone the tab that started it mirrors it.
  useTerminalsOpenedElsewhere(
    !isPhoneBuild() && booted,
    adoptShellTab,
    tabsRef,
  );
  // A tab here whose shell ended with nobody closing it is listed on every
  // paired phone too, as this desktop shows it (DL-661).
  usePublishKeptTabs(!isPhoneBuild() && booted, tabs);
  usePhoneStartsOnDesktop(isPhoneBuild(), mirrorLeafTab);

  const activeTerminalTab = useMemo(() => {
    const t = tabs.find((x) => x.id === activeId);
    return t && t.kind === "terminal" ? t : null;
  }, [tabs, activeId]);
  const activeLeafId = activeTerminalTab?.activeLeafId ?? null;

  const searchAddons = useRef<Map<number, SearchAddon>>(new Map());
  const [activeSearchAddon, setActiveSearchAddon] =
    useState<SearchAddon | null>(null);
  const searchInlineRef = useRef<SearchInlineHandle | null>(null);
  const terminalRefs = useRef<Map<number, TerminalPaneHandle>>(new Map());
  const editorRefs = useRef<Map<number, EditorPaneHandle>>(new Map());
  const previewRefs = useRef<Map<number, PreviewPaneHandle>>(new Map());
  const [activeEditorHandle, setActiveEditorHandle] =
    useState<EditorPaneHandle | null>(null);
  const [gitHistoryHandle, setGitHistoryHandle] =
    useState<GitHistorySearchHandle | null>(null);
  const { zoomIn, zoomOut, zoomReset } = useZoom();
  useApplyFonts();
  useTerminalFileDrop();
  const explorerRef = useRef<FileExplorerHandle>(null);

  // Drives session disposal off the pane tree, not React lifecycles —
  // split/unsplit re-mount components but the leaf is still live.
  const liveLeavesRef = useRef<Set<number>>(new Set());

  const clearWorkspaceState = useCallback(() => {
    for (const id of liveLeavesRef.current) disposeSession(id);
    searchAddons.current.clear();
    terminalRefs.current.clear();
    editorRefs.current.clear();
    previewRefs.current.clear();
    setActiveSearchAddon(null);
    setActiveEditorHandle(null);
  }, []);

  const workspaceEnv = useWorkspaceEnvStore((s) => s.env);
  const setWorkspaceEnv = useWorkspaceEnvStore((s) => s.setEnv);
  const {
    home,
    launchCwd,
    launchCwdResolved,
    switchWorkspace,
    adoptWorkspaceEnv,
  } = useWorkspaceSwitcher({
    tabsRef,
    workspaceEnv,
    setWorkspaceEnv,
    resetWorkspace,
    clearWorkspaceState,
  });

  const activeSpaceId = useSpaces((s) => s.activeId);
  const spacesHydrated = useSpaces((s) => s.hydrated);

  const handleWorkspaceChange = useCallback(
    async (env: WorkspaceEnv) => {
      const switched = await switchWorkspace(env);
      if (switched && activeSpaceId) {
        useSpaces.getState().setEnv(activeSpaceId, env);
      }
    },
    [switchWorkspace, activeSpaceId],
  );

  useSpacesBoot({
    ready: launchCwdResolved,
    launchCwd,
    home,
    allocId,
    replaceTabs,
    markBooted,
    setActiveSpaceForNewTabs,
    adoptWorkspaceEnv,
    reattachDesktopSession: REATTACH_DESKTOP_SESSION,
  });

  useSpacePersistence({
    tabs,
    activeId,
    activeSpaceId: activeSpaceId ?? DEFAULT_SPACE_ID,
    enabled: spacesHydrated,
  });

  // Read by the closes below, which the desktop's word starts, not a render.
  const activeIdRef = useRef(activeId);
  useEffect(() => {
    activeIdRef.current = activeId;
  }, [activeId]);

  // The phone's terminal tab `closingId` is going. The screen showing it lands
  // on another open terminal, which it then names; only with none left does
  // it land on the board (DL-686 item 2). A space is never left empty either,
  // and the board needs no terminal.
  const landAfterPhoneTerminal = useCallback(
    (closingId: number) => {
      const now = tabsRef.current;
      const closing = now.find((t) => t.id === closingId);
      if (closing === undefined) return;
      const alone = !now.some(
        (t) => t.id !== closingId && t.spaceId === closing.spaceId,
      );
      if (!alone && activeIdRef.current !== closingId) return;
      const next = terminalAfterClose(now, closingId);
      if (next !== null) setActiveId(next);
      else openFeatureTab("kanban");
    },
    [setActiveId, openFeatureTab],
  );

  // Tabs for terminals the desktop no longer has are closed and said so where
  // the link is.
  usePhoneLaunchMirror(
    isPhoneBuild() && spacesHydrated,
    tabsRef,
    attachDesktopSessionTab,
    (gone) => {
      landAfterPhoneTerminal(gone.tabId);
      closeTab(gone.tabId);
      sayTabGone(
        `gone:${gone.tabId}`,
        gone.name,
        gone.sessionId,
        listedComputer(),
        gone.tabId,
      );
    },
    mirrorLeafTab,
  );

  // A terminal the computer no longer has, learned by a keystroke rather than
  // by the list: its number is never handed out again. Its pane closes as a
  // tab the list drops does, with the same words.
  useEffect(() => {
    if (!isPhoneBuild()) return;
    return subscribePtyGone((leafId) => {
      const now = tabsRef.current;
      const tab = now.find(
        (t) => t.kind === "terminal" && hasLeaf(t.paneTree, leafId),
      );
      if (tab?.kind !== "terminal") return;
      // Only the tab's last pane takes the tab with it.
      if (leafIds(tab.paneTree).length === 1) landAfterPhoneTerminal(tab.id);
      // Read before the pane closes, and said by the name the terminal list
      // gave it: a line naming it by its folder names nothing the reader saw
      // in that list.
      const pty = desktopPtyForLeaf(leafId);
      const name = shownName(tab, pty);
      closePaneByLeaf(leafId);
      sayTabGone(`gone-leaf:${leafId}`, name, pty, listedComputer(), tab.id);
    });
  }, [closePaneByLeaf, landAfterPhoneTerminal]);

  // A pane whose terminal a person closed, wherever: it goes (DL-660 item 2).
  const closeClosedLeaf = useCallback(
    (leafId: number) =>
      closeClosedTerminal(tabsRef.current, leafId, closePaneByLeaf, () =>
        openFeatureTab("kanban"),
      ),
    [closePaneByLeaf, openFeatureTab],
  );
  // The phone's tabs mirror desktop terminals and follow its listing above.
  useCloseUnlistedTerminals(!isPhoneBuild(), tabsRef, closeClosedLeaf);
  useShellsReadAgain(
    !isPhoneBuild() && booted,
    tabsRef,
    closeClosedLeaf,
    adoptShellTab,
  );

  const prevSpaceRef = useRef(activeSpaceId);
  useEffect(() => {
    if (!spacesHydrated || !activeSpaceId) return;
    setActiveSpaceForNewTabs(activeSpaceId);
    const prev = prevSpaceRef.current;
    prevSpaceRef.current = activeSpaceId;
    if (prev === null || prev === activeSpaceId) return;
    const meta = useSpaces
      .getState()
      .spaces.find((s) => s.id === activeSpaceId);
    if (meta) void adoptWorkspaceEnv(meta.env);
    const inSpace = tabsRef.current.filter((t) => t.spaceId === activeSpaceId);
    if (inSpace.length === 0) return;
    // Keep the active tab if it already belongs to the newly active space (a
    // cross-space jump set it explicitly); else fall to the space's last tab.
    if (inSpace.some((t) => t.id === activeId)) return;
    setActiveId(inSpace[inSpace.length - 1].id);
  }, [
    activeSpaceId,
    activeId,
    spacesHydrated,
    setActiveSpaceForNewTabs,
    setActiveId,
    adoptWorkspaceEnv,
  ]);

  const [switcherOpen, setSwitcherOpen] = useState(false);

  const spaceTabs = useMemo(
    () => tabs.filter((t) => t.spaceId === (activeSpaceId ?? DEFAULT_SPACE_ID)),
    [tabs, activeSpaceId],
  );

  const {
    groups: sidebarGroups,
    isViewShowing,
    cycleView: cycleSidebarView,
    showView: showSidebarView,
    foldView: foldSidebarView,
    toggleExplorerFocus,
  } = useSidebarLayout<SidebarPanelContext>(SIDEBAR_PANELS, explorerRef);

  const [dockFolded, setDockFolded] = useState<
    Partial<Record<"primary" | "secondary", boolean>>
  >({});
  // Each sidebar drawn open at least once this session: a fold after that is
  // one the window forced, given back once there is room (DL-606).
  const drawnOpen = useRef<Partial<Record<"primary" | "secondary", boolean>>>(
    {},
  );

  const compact = useCompactLayout();
  const bothSidebarsFit = useBothSidebarsFit();
  // Read once, before the first render, as every sidebar's start is.
  const [savedLayout] = useState(() => workbenchBoot().row);
  const { drawerOpen, setDrawerOpen, toggleSidebar, closeDrawerAfter } =
    useSidebarDrawer(compact, sidebarGroups.primary.toggle);
  const phoneDrawer = usePhoneDrawer(drawerOpen, setDrawerOpen);

  // The main area's views beside the tab stack (desktop only; the phone keeps
  // the board and graph as tabs, one screen at a time).
  const [mainViews, setMainViewsState] = useState<MainViews>(() => {
    const row = workbenchBoot().row;
    const start = compact
      ? DEFAULT_MAIN
      : resolveMain(
          row ? { order: row.regions.main, minimized: row.minimized } : null,
          (id) => KIND_OF_VIEW.has(id),
        );
    seedMain(start);
    return start;
  });
  const updateMain = useCallback((change: (m: MainViews) => MainViews) => {
    setMainViewsState((prev) => {
      const next = change(prev);
      if (next !== prev) saveMain(next);
      return next;
    });
  }, []);

  // Where focus should land after a view action; `seq` re-sends a request.
  const [focusReq, setFocusReq] = useState<{
    id: string;
    target: "view" | "edge";
    seq: number;
  } | null>(null);
  const requestFocus = useCallback(
    (id: string, target: "view" | "edge") =>
      setFocusReq((prev) => ({ id, target, seq: (prev?.seq ?? 0) + 1 })),
    [],
  );
  const [announcement, setAnnouncement] = useState("");
  const [boardCardOpen, setBoardCardOpen] = useState(false);
  const [narrowCardWindow, setNarrowCardWindow] = useState(
    () => window.matchMedia(COMPACT_QUERY).matches,
  );
  useEffect(() => {
    const query = window.matchMedia(COMPACT_QUERY);
    const changed = () => setNarrowCardWindow(query.matches);
    query.addEventListener("change", changed);
    return () => query.removeEventListener("change", changed);
  }, []);

  const inMain = useCallback(
    (kind: FeatureKind) => !compact && isOpen(mainViews, FEATURE_VIEW[kind]),
    [compact, mainViews],
  );

  // A view is in ONE place: open in the main area, or live in its sidebar.
  const expandFeature = useCallback(
    (kind: FeatureKind) => {
      const view = FEATURE_VIEW[kind];
      updateMain((m) => openView(m, view));
      // Its sidebar would show only a way back; give the room to the view. A
      // sidebar showing something else keeps showing it.
      if (isViewShowing(view)) foldSidebarView(view);
      requestFocus(view, "view");
    },
    [updateMain, isViewShowing, foldSidebarView, requestFocus],
  );

  const dockFeature = useCallback(
    (kind: FeatureKind) => {
      const view = FEATURE_VIEW[kind];
      updateMain((m) => closeView(m, view));
      showSidebarView(view);
      requestFocus(view, "view");
      setAnnouncement(`${VIEW_NAME[kind]} moved to the sidebar`);
    },
    [updateMain, showSidebarView, requestFocus],
  );

  const viewName = useCallback((id: string) => {
    if (id === TABS_VIEW) return TABS_VIEW_NAME;
    const kind = KIND_OF_VIEW.get(id);
    return kind ? VIEW_NAME[kind] : id;
  }, []);

  const restoreMainView = useCallback(
    (id: string) => {
      if (mainViews.minimized.includes(id))
        setAnnouncement(`${viewName(id)} restored`);
      updateMain((m) => restoreView(m, id));
      requestFocus(id, "view");
    },
    [mainViews, updateMain, requestFocus, viewName],
  );

  // One app, one window. The phone opens a tab; the desktop brings the view
  // forward in the main area, opening it there if it is not open yet.
  const openHyllaFeature = useCallback(
    (kind: FeatureKind) => {
      if (compact) {
        openFeatureTab(kind);
        return;
      }
      const view = FEATURE_VIEW[kind];
      if (!isOpen(mainViews, view)) {
        expandFeature(kind);
        return;
      }
      restoreMainView(view);
    },
    [compact, openFeatureTab, mainViews, expandFeature, restoreMainView],
  );
  const openFeatureFromDrawer = useMemo(
    () => closeDrawerAfter(openHyllaFeature),
    [closeDrawerAfter, openHyllaFeature],
  );

  const openGraphFeature = useCallback(
    () => openHyllaFeature("graph"),
    [openHyllaFeature],
  );

  /** Shows a view wherever it lives: its main-area place, else its sidebar. */
  const showFeature = useCallback(
    (kind: FeatureKind) => {
      const view = FEATURE_VIEW[kind];
      if (compact || isOpen(mainViews, view) || !LIVE_IN_SIDEBAR[kind]) {
        openHyllaFeature(kind);
        return;
      }
      showSidebarView(view);
      requestFocus(view, "view");
    },
    [compact, mainViews, openHyllaFeature, showSidebarView, requestFocus],
  );
  const showBoard = useCallback(() => showFeature("kanban"), [showFeature]);

  const minimizeMainView = useCallback(
    (id: string) => {
      if (id === TABS_VIEW) return;
      updateMain((m) => minimizeView(m, id));
      requestFocus(id, "edge");
      setAnnouncement(`${viewName(id)} minimized`);
    },
    [updateMain, requestFocus, viewName],
  );

  const moveMainView = useCallback(
    (id: string, by: -1 | 1) => {
      const at = mainViews.order.indexOf(id);
      if (at < 0 || at + by < 0 || at + by >= mainViews.order.length) return;
      updateMain((m) => moveView(m, id, by));
      if (id !== TABS_VIEW) requestFocus(id, "view");
      setAnnouncement(`${viewName(id)} moved ${by < 0 ? "left" : "right"}`);
    },
    [mainViews, updateMain, requestFocus, viewName],
  );

  const swapMainViews = useCallback(
    (a: string, b: string) => {
      updateMain((m) => swapViews(m, a, b));
      if (a !== TABS_VIEW) requestFocus(a, "view");
      setAnnouncement(`${viewName(a)} swapped with ${viewName(b)}`);
    },
    [updateMain, requestFocus, viewName],
  );

  const focusKeyFor = (id: string, target: "view" | "edge"): number | null =>
    focusReq !== null && focusReq.id === id && focusReq.target === target
      ? focusReq.seq
      : null;

  useEffect(() => {
    reportLoadError();
    void importLegacyLayout();
  }, []);

  // A space saved with a board or graph TAB (the phone's way) opens those as
  // views beside the tabs on the desktop, once, and the tabs go.
  useEffect(() => {
    if (compact) return;
    const adopt = adoptFeatureTabs(tabs, FEATURE_KINDS);
    if (adopt === null) return;
    updateMain((m) =>
      adopt.kinds.reduce((acc, k) => openView(acc, FEATURE_VIEW[k]), m),
    );
    for (const space of adopt.shellsFor) newTabInSpace(space);
    for (const id of adopt.close) closeTab(id);
  }, [compact, tabs, updateMain, newTabInSpace, closeTab]);

  // Reuses the shell the first screen already opened beside itself rather than
  // stacking a second one.
  const focusTerminalTab = useCallback(() => {
    const existing = tabs.find((t) => t.kind === "terminal");
    if (existing) setActiveId(existing.id);
    else newTab();
  }, [tabs, setActiveId, newTab]);
  const desktopSessions = useMemo(
    () =>
      isPhoneBuild()
        ? {
            device: thisDevice(),
            onAttach: closeDrawerAfter((remote: RemoteTarget) => {
              const tabId = attachDesktopSessionTab(remote);
              // A shell already open is shown where it is, which may be
              // another space; a new tab is made in this one.
              const space = tabsRef.current.find(
                (t) => t.id === tabId,
              )?.spaceId;
              if (space && space !== useSpaces.getState().activeId) {
                useSpaces.getState().setActive(space);
              }
            }),
          }
        : null,
    [closeDrawerAfter, attachDesktopSessionTab],
  );

  const [newEditorOpen, setNewEditorOpen] = useState(false);
  const [runWorkflowOpen, setRunWorkflowOpen] = useState(false);
  const [commandPaletteOpen, setCommandPaletteOpen] = useState(false);
  const [paletteInitialMode, setPaletteInitialMode] = useState<
    "commands" | "content"
  >("commands");
  const openCommandPalette = useCallback(
    (mode: "commands" | "content" = "commands") => {
      setPaletteInitialMode(mode);
      setCommandPaletteOpen(true);
    },
    [],
  );
  const miniOpen = useChatStore((s) => s.mini.open);
  const miniPresence = usePresence(miniOpen, 200);
  const openMini = useChatStore((s) => s.openMini);
  const toggleMini = useChatStore((s) => s.toggleMini);
  const focusInput = useChatStore((s) => s.focusInput);
  const openPanel = useChatStore((s) => s.openPanel);
  const panelOpen = useChatStore((s) => s.panelOpen);
  const setLive = useChatStore((s) => s.setLive);
  const respondToApproval = useChatStore((s) => s.respondToApproval);

  const { hasComposer, keysLoaded } = useAiBootstrap();

  const activeTab = tabs.find((t) => t.id === activeId);
  const boardShown = boardOnScreen({
    compact,
    activeTabKind: activeTab?.kind,
    main: mainViews,
    view: FEATURE_VIEW.kanban,
    inSidebar: LIVE_IN_SIDEBAR.kanban && isViewShowing(FEATURE_VIEW.kanban),
  });
  const fullWidthCard =
    !compact && narrowCardWindow && boardShown && boardCardOpen;
  const hiddenWorkspaceRow = useRef<HTMLDivElement | null>(null);
  const fullWidthCardHost = useRef<HTMLDivElement | null>(null);
  const focusedBeforeTakeover =
    fullWidthCard &&
    hiddenWorkspaceRow.current?.contains(document.activeElement) &&
    !(
      document.activeElement instanceof Element &&
      document.activeElement.closest('[data-testid="kanban-card-detail"]')
    );
  useLayoutEffect(() => {
    if (!focusedBeforeTakeover) return;
    fullWidthCardHost.current
      ?.querySelector<HTMLElement>('[data-testid="kanban-card-back"]')
      ?.focus({ preventScroll: true });
  }, [focusedBeforeTakeover]);
  const isTerminalTab = activeTab?.kind === "terminal";
  // A terminal on screen has been seen: what it said is read, so its count
  // leaves the phone's bar and the bell (DL-556 item 3).
  const markTabRead = useAgentStore((s) => s.markTabRead);
  useEffect(() => {
    if (isTerminalTab) markTabRead(activeId);
  }, [isTerminalTab, activeId, markTabRead]);
  // A line about one terminal goes when the person moves to another one
  // (DL-685 item 5): the phone's lines sit over whatever tab is on screen,
  // and a close line names the tab it lands on (DL-686 item 2).
  const activeName = useTerminalOnScreen(activeId, activeTab);
  const boardNews = useBoardNews(isPhoneBuild(), activeTab?.kind === "kanban");
  const isBlockTab = activeTerminalTab?.blocks === true;
  const isEditorTab = activeTab?.kind === "editor";
  const isGitHistoryTab = activeTab?.kind === "git-history";
  // Back with nothing drawn over the tabs returns to the tab before.
  const tabTrail = useTabTrail(activeId, setActiveId, (id) =>
    tabsRef.current.some((t) => t.id === id),
  );
  // A tapped question push lands on the board; the board opens the question.
  // On the phone the board is a tab, and closing the question is a step back
  // to the tab the push took the reader from, if it is still there. On the
  // desktop the board is a view: one already on screen, in the main area or
  // its sidebar, opens the question where it is, and one that is not is
  // shown where it lives, never moved.
  // On the desktop the board is a view, so the way back undoes where the
  // push brought it forward, and focus goes back where the person was.
  const boardPlace = (): BoardPlace => {
    const view = FEATURE_VIEW.kanban;
    const group = [sidebarGroups.primary, sidebarGroups.secondary].find((g) =>
      g.panels.some((p) => p.id === view),
    );
    return {
      inMain: isOpen(mainViews, view),
      minimized: mainViews.minimized.includes(view),
      sidebarShows: group?.activeView ?? null,
    };
  };
  const placeNow = useRef(boardPlace);
  placeNow.current = boardPlace;
  const undoBoard = useRef({ updateMain, showSidebarView, foldSidebarView });
  undoBoard.current = { updateMain, showSidebarView, foldSidebarView };
  // Where focus would go back to from what last took it, read as it took it:
  // a bell row's list is gone, and focus with it, by the time its push is
  // read (`focusBeforePush`).
  const lastFocused = useRef<HTMLElement | null>(null);
  useEffect(() => {
    const note = (e: FocusEvent) => {
      if (e.target instanceof Element)
        lastFocused.current = focusToReturnTo(e.target);
    };
    document.addEventListener("focusin", note, true);
    return () => document.removeEventListener("focusin", note, true);
  }, []);
  const leaveDesktopForBoard = useCallback(() => {
    const before = placeNow.current();
    const focus = focusBeforePush(document.activeElement, lastFocused.current);
    return () => {
      const view = FEATURE_VIEW.kanban;
      const act = undoBoard.current;
      for (const step of returnSteps(before, placeNow.current(), view)) {
        if (step.kind === "close-main")
          act.updateMain((m) => closeView(m, view));
        else if (step.kind === "minimize")
          act.updateMain((m) => minimizeView(m, view));
        else if (step.show === null) act.foldSidebarView(view);
        else act.showSidebarView(step.show);
      }
      if (focus?.isConnected) requestAnimationFrame(() => focus.focus());
    };
  }, []);
  // Not before the saved tabs are back: restoring them sets the saved front
  // tab, which would replace a board a cold start's tap opened first.
  useOpenBoardOnLinkedQuestion(
    () => showFeature("kanban"),
    boardShown,
    compact ? () => tabTrail.returnHere() : leaveDesktopForBoard,
    booted,
  );

  useEditorFileSync({ tabs, tabsRef, editorRefs });
  useDraftNotice(isPhoneBuild(), (path) => {
    openFileTab(path, true);
  });
  useThemeFileEditing({ tabsRef, openFileTab });

  const shellFolders = useShellFolders(activeId, !isPhoneBuild());
  const { explorerRoot, inheritedCwdForNewTab } = useWorkspaceCwd(
    activeTab,
    tabs,
    launchCwd ?? home,
    shellFolders,
  );

  useWindowTitle(activeTab, explorerRoot);
  // A new attachment goes to the project the desktop has open: the desktop
  // opens the project of the terminal the person works in, and the phone
  // follows it rather than guessing from a mirrored terminal.
  const openProjectClient = useMemo(() => createHyllaClient(), []);
  useOpenProjectSync(openProjectClient, isPhoneBuild() ? null : explorerRoot);

  useEffect(() => {
    setActiveSearchAddon(
      activeLeafId !== null
        ? (searchAddons.current.get(activeLeafId) ?? null)
        : null,
    );
    setActiveEditorHandle(editorRefs.current.get(activeId) ?? null);
  }, [activeId, activeLeafId]);

  const handleSearchReady = useCallback(
    (leafId: number, addon: SearchAddon) => {
      searchAddons.current.set(leafId, addon);
      if (leafId === activeLeafId) setActiveSearchAddon(addon);
    },
    [activeLeafId],
  );

  const disposeTab = useCallback(
    (id: number) => {
      // Terminal-leaf-keyed maps (terminalRefs/searchAddons) are pruned by
      // the effect below as the pane tree changes; only the tab-id-keyed
      // handles need explicit cleanup here.
      editorRefs.current.delete(id);
      previewRefs.current.delete(id);
      closeTab(id);
    },
    [closeTab],
  );

  const {
    terminalCloseError,
    handleClosePane,
    pendingCloseTab,
    pendingTerminalCloseTab,
    pendingDeleteTabs,
    handleClose,
    confirmClose,
    cancelClose,
    confirmTerminalClose,
    cancelTerminalClose,
    confirmDeleteClose,
    cancelDeleteClose,
    handlePathDeleted,
  } = useTabCloseGuards({ tabs, disposeTab, disposePane: closePaneByLeaf });

  const {
    pendingAppClose,
    appCloseError,
    appCloseSaving,
    appCloseNotSaved,
    confirmAppClose,
    cancelAppClose,
  } =
    // The phone has no quit to ask about: iOS ends the app without asking.
    useAppCloseGuard(tabsRef, { enabled: !isPhoneBuild() });

  // A file closed with unsaved changes is saved, or reverted (DL-456 item
  // 4). Revert drops the copy the phone keeps until a save or a revert.
  const revertAndClose = useCallback(() => {
    const closing = tabsRef.current.find((t) => t.id === pendingCloseTab);
    if (closing?.kind === "editor") clearDraft(closing.path);
    confirmClose();
  }, [pendingCloseTab, confirmClose]);
  const saveAndClose = useCallback(async () => {
    if (pendingCloseTab === null) return;
    const saved = await saveActiveEditor(
      editorRefs.current.get(pendingCloseTab),
    );
    // A failed save says why where saves always do, and the file stays open.
    if (saved === true) confirmClose();
  }, [pendingCloseTab, confirmClose]);

  useEffect(() => {
    const live = new Set<number>();
    for (const t of tabs) {
      if (t.kind === "terminal") {
        for (const id of leafIds(t.paneTree)) live.add(id);
      }
    }
    for (const id of liveLeavesRef.current) {
      if (!live.has(id)) disposeSession(id);
    }
    liveLeavesRef.current = live;
    for (const k of [...terminalRefs.current.keys()])
      if (!live.has(k)) terminalRefs.current.delete(k);
    for (const k of [...searchAddons.current.keys()])
      if (!live.has(k)) searchAddons.current.delete(k);
  }, [tabs]);

  // Most-recently-used tab ids, most recent first, pruned to live tabs. Drives
  // the Ctrl+Tab quick switcher so it cycles by recency, not strip order.
  const mruRef = useRef<number[]>([activeId]);
  useEffect(() => {
    mruRef.current = [
      activeId,
      ...mruRef.current.filter((id) => id !== activeId),
    ];
  }, [activeId]);
  useEffect(() => {
    const live = new Set(tabs.map((t) => t.id));
    mruRef.current = mruRef.current.filter((id) => live.has(id));
  }, [tabs]);

  const getSwitcherOrder = useCallback(() => {
    const space = activeSpaceId ?? DEFAULT_SPACE_ID;
    const inSpace = tabsRef.current
      .filter((t) => t.spaceId === space)
      .map((t) => t.id);
    const present = new Set(inSpace);
    const ordered = mruRef.current.filter((id) => present.has(id));
    for (const id of inSpace) if (!ordered.includes(id)) ordered.push(id);
    return [activeId, ...ordered.filter((id) => id !== activeId)];
  }, [activeId, activeSpaceId]);

  const { state: switcherState, step: stepSwitcher } = useTabSwitcher({
    getOrder: getSwitcherOrder,
    onCommit: (id) => {
      if (tabsRef.current.some((t) => t.id === id)) setActiveId(id);
    },
  });

  const cycleSpace = useCallback((delta: 1 | -1) => {
    const { spaces, activeId: sid, setActive } = useSpaces.getState();
    if (spaces.length < 2) return;
    const idx = spaces.findIndex((s) => s.id === sid);
    const next = (idx + delta + spaces.length) % spaces.length;
    setActive(spaces[next].id);
  }, []);

  const captureActiveSelection = useCallback((): string | null => {
    const t = tabs.find((x) => x.id === activeId);
    if (!t) return null;
    if (t.kind === "terminal") {
      const lid = t.activeLeafId;
      return terminalRefs.current.get(lid)?.getSelection() ?? null;
    }
    if (t.kind === "editor") {
      return editorRefs.current.get(activeId)?.getSelection() ?? null;
    }
    return null;
  }, [tabs, activeId]);

  const togglePanelAndFocus = useCallback(() => {
    if (!hasComposer) {
      void openSettingsWindow("models");
      return;
    }
    if (panelOpen) {
      useChatStore.getState().closePanel();
    } else {
      openPanel();
      focusInput(null);
    }
  }, [hasComposer, panelOpen, openPanel, focusInput]);

  const attachSelection = useChatStore((s) => s.attachSelection);

  const handleAttachFileToAgent = useCallback(
    (path: string) => {
      if (!hasComposer) {
        void openSettingsWindow("models");
        return;
      }
      // Dispatch a window event the composer listens for. Same pattern as
      // selections — keeps file-explorer decoupled from the AI module.
      window.dispatchEvent(
        new CustomEvent<string>("hylla:ai-attach-file", { detail: path }),
      );
      openPanel();
      focusInput(null);
    },
    [hasComposer, openPanel, focusInput],
  );

  const askFromSelection = useCallback(() => {
    if (!hasComposer) {
      void openSettingsWindow("models");
      return;
    }
    const selection = captureActiveSelection();
    if (!selection?.trim()) {
      focusInput(null);
      return;
    }
    const source: "terminal" | "editor" =
      activeTab?.kind === "editor" ? "editor" : "terminal";
    attachSelection(selection, source);
  }, [
    hasComposer,
    captureActiveSelection,
    focusInput,
    attachSelection,
    activeTab,
  ]);

  const { askPopup, setAskPopup, onAskFromSelection } = useSelectionAskAi({
    captureActiveSelection,
    askFromSelection,
  });
  const askPresence = usePresence(Boolean(askPopup), 120);

  const openNewTabHere = useCallback(() => {
    newTab(inheritedCwdForNewTab());
  }, [newTab, inheritedCwdForNewTab]);
  // A leaf that started nothing holds no terminal, so it goes; a space it
  // leaves empty gets the board, as a closed mirror's does.
  const dropNothingStarted = useCallback(
    (leafId: number) => {
      const now = tabsRef.current;
      const tab = now.find(
        (t) => t.kind === "terminal" && hasLeaf(t.paneTree, leafId),
      );
      if (tab?.kind !== "terminal") return;
      if (
        leafIds(tab.paneTree).length === 1 &&
        !now.some((t) => t.id !== tab.id && t.spaceId === tab.spaceId)
      ) {
        openFeatureTab("kanban");
      }
      closePaneByLeaf(leafId);
    },
    [closePaneByLeaf, openFeatureTab],
  );
  const openNewTab = usePhoneNewTerminal(
    isPhoneBuild(),
    openNewTabHere,
    dropNothingStarted,
  );

  const openNewPrivateTab = useCallback(() => {
    newPrivateTab(inheritedCwdForNewTab());
  }, [newPrivateTab, inheritedCwdForNewTab]);

  const openNewBlockTab = useCallback(() => {
    newBlockTab(inheritedCwdForNewTab());
  }, [newBlockTab, inheritedCwdForNewTab]);

  const sendCd = useCallback(
    (path: string) => {
      if (activeLeafId === null) return;
      const term = terminalRefs.current.get(activeLeafId);
      if (!term) return;
      term.write(`cd ${quoteShellArg(path)}\r`);
      term.focus();
    },
    [activeLeafId],
  );

  const cdInNewTab = useCallback(
    (path: string) => {
      const tabId = newTab(path);
      setTimeout(() => {
        const tab = tabsRef.current.find((x) => x.id === tabId);
        if (tab?.kind !== "terminal") return;
        const t = terminalRefs.current.get(tab.activeLeafId);
        if (!t) return;
        t.write(`cd ${quoteShellArg(path)}\r`);
        t.focus();
      }, 80);
    },
    [newTab],
  );

  const handleOpenFile = useCallback(
    (path: string, pin?: boolean) => {
      // Markdown opens in its rendered view by default; a per-tab toggle flips
      // it to the raw editor. Other files default to preview (pin=false);
      // explicit actions like context-menu "Open" pass pin=true to persist.
      if (isMarkdownPath(path)) newMarkdownTab(path);
      else openFileTab(path, pin ?? false);
    },
    [openFileTab, newMarkdownTab],
  );
  const { inPlace } = tabTrail;
  const openCardFile = useCallback(
    (path: string, linked: LinkedFile) =>
      openCardFileIn(path, linked, {
        open: (p) => handleOpenFile(p, true),
        inPlace,
        pathOf: (id) => {
          const tab = tabsRef.current.find((t) => t.id === id);
          return tab !== undefined && "path" in tab ? tab.path : undefined;
        },
      }),
    [handleOpenFile, inPlace],
  );

  const handlePathRenamed = useCallback(
    (from: string, to: string) => {
      for (const t of tabs) {
        if (t.kind !== "editor") continue;
        if (t.path === from) {
          const i = to.lastIndexOf("/");
          updateTab(t.id, { path: to, title: i === -1 ? to : to.slice(i + 1) });
        } else if (t.path.startsWith(`${from}/`)) {
          const suffix = t.path.slice(from.length);
          const newPath = `${to}${suffix}`;
          const i = newPath.lastIndexOf("/");
          updateTab(t.id, {
            path: newPath,
            title: i === -1 ? newPath : newPath.slice(i + 1),
          });
        }
      }
    },
    [tabs, updateTab],
  );

  const activeTerminalLeafCwd =
    activeTab?.kind === "terminal"
      ? terminalTabCwd(activeTab, shellFolders)
      : null;

  // A mirrored desktop session carries no cwd until the desktop shell's next
  // OSC 7; naming the session beats reading as a terminal that has no folder.
  // The same name its tab and the terminal list give it.
  const activeSessionName =
    activeTab?.kind === "terminal" && activeTab.remote !== undefined
      ? sessionName(activeTab.remote.sessionId)
      : null;

  const activeFilePath = (() => {
    if (activeTab?.kind === "editor") return activeTab.path;
    if (activeTab?.kind === "git-diff") {
      if (/^([A-Za-z]:|\/|\\)/.test(activeTab.path)) return activeTab.path;
      const root = activeTab.repoRoot.replace(/[\\/]+$/, "");
      const rel = activeTab.path.replace(/^[\\/]+/, "");
      return `${root}/${rel}`;
    }
    if (activeTab?.kind === "git-commit-file") {
      const root = activeTab.repoRoot.replace(/[\\/]+$/, "");
      const rel = activeTab.path.replace(/^[\\/]+/, "");
      return `${root}/${rel}`;
    }
    return null;
  })();
  const explorerActiveFilePath =
    activeTab?.kind === "editor" || activeTab?.kind === "markdown"
      ? activeTab.path
      : null;
  const { sourceControl, toggleSourceControl, openGitGraphFromContext } =
    useSourceControlContext({
      activeTab,
      tabs,
      activeTerminalLeafCwd,
      explorerRoot,
      launchCwd,
      launchCwdResolved,
      home,
      isViewShowing,
      cycleSidebarView,
      openCommitHistoryTab,
    });
  const explorerGitDecorations = usePreferencesStore(
    (s) => s.explorerGitDecorations,
  );

  const openPreviewTab = useCallback(
    (url: string) => {
      const id = newPreviewTab(url);
      // Focus the address bar if the URL is empty so the user can type.
      if (!url) {
        setTimeout(() => previewRefs.current.get(id)?.focusAddressBar(), 0);
      }
      return id;
    },
    [newPreviewTab],
  );

  const splitActivePaneInActiveTab = useCallback(
    (dir: "row" | "col") => {
      const t = tabsRef.current.find((x) => x.id === activeId);
      if (t?.kind !== "terminal") return;
      splitActivePane(activeId, dir);
    },
    [activeId, splitActivePane],
  );

  const handleCloseTabOrPane = useCallback(() => {
    const t = tabsRef.current.find((x) => x.id === activeId);
    if (t?.kind === "terminal" && leafIds(t.paneTree).length > 1) {
      void handleClosePane(t.activeLeafId);
      return;
    }
    void handleClose(activeId);
  }, [activeId, handleClosePane, handleClose]);

  const [zenMode, setZenMode] = useState(false);

  const activateAgentTarget = useActivateTerminalTarget(
    tabsRef,
    setActiveId,
    focusPane,
  );

  const shortcutHandlers = useMemo<ShortcutHandlers>(
    () => ({
      "commandPalette.open": () => openCommandPalette("commands"),
      "commandPalette.content": () => openCommandPalette("content"),
      "tab.new": openNewTab,
      "tab.newBlock": openNewBlockTab,
      "tab.newPrivate": openNewPrivateTab,
      "tab.newPreview": () => openPreviewTab(""),
      "tab.newEditor": () => setNewEditorOpen(true),
      "tab.close": handleCloseTabOrPane,
      "tab.next": () => stepSwitcher(1),
      "tab.prev": () => stepSwitcher(-1),
      "tab.selectByIndex": (e) =>
        selectByIndex(
          parseInt(e.key, 10) - 1,
          activeSpaceId ?? DEFAULT_SPACE_ID,
        ),
      "space.next": () => cycleSpace(1),
      "space.prev": () => cycleSpace(-1),
      "space.overview": () => setSwitcherOpen(true),
      "pane.splitRight": () => splitActivePaneInActiveTab("row"),
      "pane.splitDown": () => splitActivePaneInActiveTab("col"),
      "pane.focusNext": () => focusNextPaneInTab(activeId, 1),
      "pane.focusPrev": () => focusNextPaneInTab(activeId, -1),
      "pane.source": toggleSourceControl,
      "terminal.clear": () => {
        clearFocusedTerminal();
      },
      "terminal.reset": () =>
        resetTabTerminal(
          tabsRef.current.find((t) => t.id === activeId) ?? null,
        ),
      "terminal.toggleInput": () =>
        window.dispatchEvent(new CustomEvent(TOGGLE_BLOCK_INPUT_EVENT)),
      "blocks.prev": () => navigateFocusedBlocks(-1),
      "blocks.next": () => navigateFocusedBlocks(1),
      "search.focus": () => {
        const editor = editorRefs.current.get(activeId);
        if (editor) editor.openSearch();
        else searchInlineRef.current?.focus();
      },
      // The dispatcher binds these only on a build with the in-app chat
      // (`shortcutOnThisBuild`), so no build without it reaches them by key.
      "ai.toggle": togglePanelAndFocus,
      "ai.toggleMini": () => {
        if (!hasComposer) {
          void openSettingsWindow("models");
          return;
        }
        toggleMini();
      },
      "ai.askSelection": askFromSelection,
      "agent.focusAttention": () => {
        const t = nextAttentionTarget();
        if (t) activateAgentTarget(t.tabId, t.leafId);
      },
      "settings.open": () => void openSettingsWindow(),
      "sidebar.toggle": toggleSidebar,
      "explorer.focus": toggleExplorerFocus,
      "view.zoomIn": zoomIn,
      "view.zoomOut": zoomOut,
      "view.zoomReset": zoomReset,
      "view.zenMode": () => setZenMode((v) => !v),
      "hylla.showBoard": () => showFeature("kanban"),
      "hylla.showGraph": () => showFeature("graph"),
      "view.minimize": () => {
        const id = focusedMainView();
        if (id !== null) minimizeMainView(id);
      },
      "view.moveLeft": () => {
        const id = focusedMainView();
        if (id !== null) moveMainView(id, -1);
      },
      "view.moveRight": () => {
        const id = focusedMainView();
        if (id !== null) moveMainView(id, 1);
      },
      "editor.undo": () => editorRefs.current.get(activeId)?.undo(),
      "editor.redo": () => editorRefs.current.get(activeId)?.redo(),
      "editor.aiComplete": () =>
        editorRefs.current.get(activeId)?.triggerAiComplete(),
      "editor.codeComplete": () =>
        editorRefs.current.get(activeId)?.triggerCodeComplete(),
    }),
    [
      activeId,
      openCommandPalette,
      stepSwitcher,
      cycleSpace,
      handleCloseTabOrPane,
      openNewTab,
      openNewBlockTab,
      openNewPrivateTab,
      openPreviewTab,
      activeSpaceId,
      selectByIndex,
      splitActivePaneInActiveTab,
      focusNextPaneInTab,
      toggleSourceControl,
      hasComposer,
      togglePanelAndFocus,
      toggleMini,
      askFromSelection,
      toggleSidebar,
      toggleExplorerFocus,
      zoomIn,
      zoomOut,
      zoomReset,
      activateAgentTarget,
      showFeature,
      minimizeMainView,
      moveMainView,
    ],
  );

  const shortcutsDisabled = useCallback(
    (id: ShortcutId, e: KeyboardEvent) => {
      if (
        id === "editor.undo" ||
        id === "editor.redo" ||
        id === "editor.aiComplete" ||
        id === "editor.codeComplete"
      ) {
        return activeTab?.kind !== "editor";
      }
      if (id === "ai.askSelection") {
        const target =
          (e.target as HTMLElement | null) ?? document.activeElement;
        const inTerminal = !!(target as HTMLElement | null)?.closest?.(
          ".xterm",
        );
        if (!inTerminal) return false;
        const sel = captureActiveSelection();
        return !sel?.trim();
      }
      if (id === "terminal.clear") {
        // Only intercept ⌘K while a terminal is focused; elsewhere let the key
        // fall through (we never preventDefault when disabled).
        const target =
          (e.target as HTMLElement | null) ?? document.activeElement;
        return !(target as HTMLElement | null)?.closest?.(".xterm");
      }
      if (
        id === "terminal.toggleInput" ||
        id === "blocks.prev" ||
        id === "blocks.next"
      ) {
        return !(activeTab?.kind === "terminal" && activeTab.blocks === true);
      }
      if (id === "sidebar.toggle") {
        // Ctrl+B is also Claude Code's "run in background" key. While a terminal
        // is focused, let Ctrl+B reach the shell/Claude instead of toggling the
        // sidebar. Ctrl+Shift+B (second binding) still toggles it from anywhere.
        const target =
          (e.target as HTMLElement | null) ?? document.activeElement;
        const inTerminal = !!(target as HTMLElement | null)?.closest?.(
          ".xterm",
        );
        // Only defer the plain (no-shift) Ctrl/⌘+B binding; the Shift variant
        // is the always-on toggle and is never claimed by the terminal.
        return inTerminal && !e.shiftKey;
      }
      return false;
    },
    [activeTab, captureActiveSelection],
  );

  useGlobalShortcuts(shortcutHandlers, { isDisabled: shortcutsDisabled });
  useSaveShortcut(() => editorRefs.current.get(activeId));

  const registerTerminalHandle = useCallback(
    (leafId: number, h: TerminalPaneHandle | null) => {
      if (h) terminalRefs.current.set(leafId, h);
      else terminalRefs.current.delete(leafId);
    },
    [],
  );

  const registerEditorHandle = useCallback(
    (id: number, h: EditorPaneHandle | null) => {
      if (h) {
        editorRefs.current.set(id, h);
        const line = pendingGotoLine.current.get(id);
        if (line != null) {
          pendingGotoLine.current.delete(id);
          h.gotoLine(line);
        }
      } else {
        editorRefs.current.delete(id);
      }
      if (id === activeId) setActiveEditorHandle(h);
    },
    [activeId],
  );

  const registerPreviewHandle = useCallback(
    (id: number, h: PreviewPaneHandle | null) => {
      if (h) previewRefs.current.set(id, h);
      else previewRefs.current.delete(id);
    },
    [],
  );

  const handlePreviewUrl = useCallback(
    (id: number, url: string) => updateTab(id, { url }),
    [updateTab],
  );

  const authorizedCwds = useRef(new Set<string>());
  const handleTerminalCwd = useCallback(
    (leafId: number, cwd: string) => {
      setLeafCwd(leafId, cwd);
      if (cwd && !authorizedCwds.current.has(cwd)) {
        authorizedCwds.current.add(cwd);
        native.workspaceAuthorize(cwd).catch(() => {
          authorizedCwds.current.delete(cwd);
        });
      }
    },
    [setLeafCwd],
  );

  const handleFocusLeaf = useCallback(
    (tabId: number, leafId: number) => focusPane(tabId, leafId),
    [focusPane],
  );

  const onActivateAgent = activateAgentTarget;
  // A notice's Back: the tab the person was on, in its own space.
  const showTab = useCallback(
    (tabId: number) => {
      const tab = tabsRef.current.find((t) => t.id === tabId);
      if (!tab) return;
      if (tab.spaceId && tab.spaceId !== useSpaces.getState().activeId) {
        useSpaces.getState().setActive(tab.spaceId);
      }
      setActiveId(tabId);
    },
    [setActiveId],
  );

  // On the phone, a desktop terminal a push or a bell notice names opens
  // here; Back returns.
  const openDesktopTerminal = (id: number, pid: number) => {
    const back = activeId;
    return openTappedTerminal(id, pid, {
      tabs: mirrorTabs(tabsRef.current),
      // The tab it opens learns from this listing whether the desktop keeps
      // it ended, so it never asks to attach to a shell that is not there.
      list: readDesktopListing,
      show: showTab,
      attach: (sessionId, shellPid) =>
        attachDesktopSessionTab({
          ...desktopSession(thisDevice()),
          sessionId,
          // Checked against the listing before attaching, so a desktop that
          // later hands this number to another shell closes the tab.
          shellPid,
        }),
      back: () => showTab(back),
    });
  };
  useOpenLinkedTerminal(isPhoneBuild() && spacesHydrated, ({ id, pid }) =>
    openDesktopTerminal(id, pid),
  );

  // A bell notice another page kept names its terminal by the desktop's
  // number; its tab numbers are that page's.
  const onOpenNoticeElsewhere = ({ session, shellPid }: ElsewhereTarget) => {
    if (isPhoneBuild()) {
      openNoticeOnPhone(session, shellPid, openDesktopTerminal);
    } else {
      openNoticeTerminal(tabsRef.current, session, activateAgentTarget);
    }
  };

  const onActivateLocalAgent = useCallback(() => {
    openPanel();
    focusInput(null);
  }, [openPanel, focusInput]);

  const handleLeafExit = useCallback(
    (leafId: number, _code: number) => {
      const all = tabsRef.current;
      const tab = all.find(
        (t) => t.kind === "terminal" && hasLeaf(t.paneTree, leafId),
      );
      if (tab?.kind !== "terminal") return;
      // Last pane of the last tab: quit instead of respawning a shell.
      if (leafIds(tab.paneTree).length === 1 && all.length === 1) {
        void getCurrentWindow().close();
      } else if (isPhoneBuild()) {
        closePaneByLeaf(leafId);
      } else {
        // A shell ended with `exit` is a close (DL-685 item 2), said once in
        // the plain words every close is said in.
        closeClosedLeaf(leafId);
      }
    },
    [closePaneByLeaf, closeClosedLeaf],
  );

  const handleEditorDirty = useCallback(
    (id: number, dirty: boolean) => updateTab(id, { dirty }),
    [updateTab],
  );

  const handleRenameTab = useRenameTerminalTab(tabsRef, updateTab);

  const searchTarget = useMemo<SearchTarget>(() => {
    if (isTerminalTab && activeLeafId !== null && activeSearchAddon)
      return {
        kind: "terminal",
        addon: activeSearchAddon,
        focus: () => terminalRefs.current.get(activeLeafId)?.focus(),
      };
    if (isEditorTab && activeEditorHandle)
      return {
        kind: "editor",
        handle: activeEditorHandle,
        focus: () => activeEditorHandle.focus(),
      };
    if (isGitHistoryTab && gitHistoryHandle)
      return {
        kind: "git-history",
        handle: gitHistoryHandle,
        focus: () => {},
      };
    return null;
  }, [
    isTerminalTab,
    isEditorTab,
    isGitHistoryTab,
    activeLeafId,
    activeSearchAddon,
    activeEditorHandle,
    gitHistoryHandle,
  ]);

  const activeCwd = activeTerminalLeafCwd;

  const handleNewSpace = useCallback(() => {
    const { spaces, create, setActive } = useSpaces.getState();
    const meta = create({
      name: `Space ${spaces.length + 1}`,
      root: activeCwd ?? home ?? null,
      env: workspaceEnv,
    });
    setActiveSpaceForNewTabs(meta.id);
    newTab(activeCwd ?? undefined);
    setActive(meta.id);
    return meta.id;
  }, [activeCwd, home, workspaceEnv, newTab, setActiveSpaceForNewTabs]);

  const handleDeleteSpace = useCallback(
    (id: string) => {
      const nextSpaceId = useSpaces.getState().remove(id);
      if (!nextSpaceId) return;
      const root = useSpaces
        .getState()
        .spaces.find((s) => s.id === nextSpaceId)?.root;
      removeTabsForSpace(id, nextSpaceId, root ?? undefined);
    },
    [removeTabsForSpace],
  );

  const handleMoveTab = useCallback(
    (tabId: number, targetSpaceId: string) => {
      if (moveTabToSpace(tabId, targetSpaceId)) {
        useSpaces.getState().setActive(targetSpaceId);
      }
    },
    [moveTabToSpace],
  );

  const handleReorderTab = useCallback(
    (tabId: number, targetTabId: number, edge: "top" | "bottom") => {
      if (reorderTab(tabId, targetTabId, edge)) {
        const target = tabsRef.current.find((x) => x.id === targetTabId);
        if (target) useSpaces.getState().setActive(target.spaceId);
      }
    },
    [reorderTab],
  );

  const handleNewTabInSpace = useCallback(
    (spaceId: string) => {
      const root = useSpaces
        .getState()
        .spaces.find((s) => s.id === spaceId)?.root;
      newTabInSpace(spaceId, root ?? undefined);
    },
    [newTabInSpace],
  );

  const jumpToTab = useCallback(
    (tabId: number) => {
      const t = tabsRef.current.find((x) => x.id === tabId);
      if (!t) return;
      setActiveId(tabId);
      useSpaces.getState().setActive(t.spaceId);
      setSwitcherOpen(false);
    },
    [setActiveId],
  );

  const spaceSwitcher = (slot: SpaceSwitcherSlot) => (
    <SpaceSwitcher
      triggerHidden={slot.triggerHidden}
      returnFocus={slot.returnFocus}
      compact={slot.compact}
      open={switcherOpen}
      onOpenChange={setSwitcherOpen}
      tabs={tabs}
      onNewSpace={() => void handleNewSpace()}
      onDeleteSpace={handleDeleteSpace}
      onNewTabInSpace={handleNewTabInSpace}
      onJumpTab={jumpToTab}
      onCloseTab={handleClose}
      onMoveTabToSpace={handleMoveTab}
      onReorderTab={handleReorderTab}
      onReorderSpaces={(ids) => useSpaces.getState().reorder(ids)}
    />
  );

  const saveActiveFile = useCallback(() => {
    void saveActiveEditor(editorRefs.current.get(activeId));
  }, [activeId]);
  const activeEditorDirty = activeTab?.kind === "editor" && !!activeTab.dirty;

  const commandPaletteItems = useMemo(
    () =>
      commandPaletteOpen
        ? createCommandItems({
            tabs,
            activeId,
            searchTarget,
            explorerRoot,
            home,
            openNewTab,
            openNewBlock: openNewBlockTab,
            openNewPrivate: openNewPrivateTab,
            openNewEditor: () => setNewEditorOpen(true),
            openNewPreview: () => openPreviewTab(""),
            openGitGraph: openGitGraphFromContext,
            openGraph: () => openHyllaFeature("graph"),
            openKanban: () => openHyllaFeature("kanban"),
            runWorkflow: () => setRunWorkflowOpen(true),
            toggleSourceControl,
            closeActiveTabOrPane: handleCloseTabOrPane,
            splitPaneRight: () => splitActivePaneInActiveTab("row"),
            splitPaneDown: () => splitActivePaneInActiveTab("col"),
            resetTerminal: () =>
              resetTabTerminal(tabs.find((t) => t.id === activeId) ?? null),
            openTerminalSessions: () =>
              void openSettingsWindow("terminal-sessions"),
            focusSearch: () => searchInlineRef.current?.focus(),
            focusExplorerSearch: () => explorerRef.current?.focusSearch(),
            toggleSidebar,
            toggleAi: togglePanelAndFocus,
            askAiSelection: askFromSelection,
            openSettings: () => void openSettingsWindow(),
            openKeyboardShortcuts: () => void openSettingsWindow("shortcuts"),
            saveActiveFile,
            spaces: useSpaces.getState().spaces,
            activeSpaceId,
            openSpacesOverview: () => setSwitcherOpen(true),
            newSpace: () => void handleNewSpace(),
            switchSpace: (id) => useSpaces.getState().setActive(id),
          })
        : [],
    [
      commandPaletteOpen,
      tabs,
      activeId,
      searchTarget,
      explorerRoot,
      home,
      openNewTab,
      openNewBlockTab,
      openNewPrivateTab,
      openPreviewTab,
      openGitGraphFromContext,
      openHyllaFeature,
      toggleSourceControl,
      handleCloseTabOrPane,
      splitActivePaneInActiveTab,
      toggleSidebar,
      togglePanelAndFocus,
      askFromSelection,
      activeSpaceId,
      handleNewSpace,
      saveActiveFile,
    ],
  );

  const pendingGotoLine = useRef<Map<number, number>>(new Map());
  const openContentHit = useCallback(
    (path: string, line: number) => {
      const id = openFileTab(path, true);
      if (id == null) return;
      const h = editorRefs.current.get(id);
      if (h) h.gotoLine(line);
      else pendingGotoLine.current.set(id, line);
    },
    [openFileTab],
  );

  useEffect(() => {
    setLspNavigator({ openFile: openContentHit });
    return () => setLspNavigator(null);
  }, [openContentHit]);

  const insertHistoryCommand = useMemo(
    () =>
      isTerminalTab && activeLeafId !== null
        ? (cmd: string) => {
            writeToSession(activeLeafId, cmd);
            terminalRefs.current.get(activeLeafId)?.focus();
          }
        : null,
    [isTerminalTab, activeLeafId],
  );

  useAiLiveBridge({
    setLive,
    activeId,
    tabs,
    explorerRoot,
    launchCwd,
    home,
    openPreviewTab,
    newAgentTab,
    terminalRefs,
  });

  // What every panel gets. The shell hands it over; the registry decides which
  // panels exist and the declaration decides where they sit.
  const sidebarCtx: SidebarPanelContext = {
    explorerRef,
    explorerRoot,
    explorerGitDecorations,
    explorerActiveFilePath,
    sourceControl,
    onOpenFile: closeDrawerAfter(handleOpenFile),
    onPathRenamed: handlePathRenamed,
    onPathDeleted: handlePathDeleted,
    onRevealInTerminal: cdInNewTab,
    onAttachFileToAgent: handleAttachFileToAgent,
    onOpenDiff: closeDrawerAfter(openGitDiffTab),
    onOpenGitGraph: closeDrawerAfter(openGitGraphFromContext),
    onNavigateToPath: cdInNewTab,
    terminals: {
      tabs,
      activeId,
      onPick: closeDrawerAfter(jumpToTab),
      onNew: closeDrawerAfter(openNewTab),
      shells: TERMINAL_SHELLS,
    },
    featurePanel: (kind, label) =>
      compact ? (
        <FeatureLaunchPanel
          {...FEATURE_LAUNCH[kind]}
          onOpen={() => openFeatureFromDrawer(kind)}
        />
      ) : (
        <SidebarFeature
          kind={kind}
          viewId={FEATURE_VIEW[kind]}
          label={label}
          inMain={inMain(kind)}
          focusKey={focusKeyFor(FEATURE_VIEW[kind], "view")}
          onExpand={() => expandFeature(kind)}
          onGoTo={() => openHyllaFeature(kind)}
          onMoveHere={() => dockFeature(kind)}
        />
      ),
  };

  const withMainViews = (tabArea: ReactNode) =>
    compact ? (
      tabArea
    ) : (
      <MainViewsArea
        views={mainViews}
        tabs={tabArea}
        nameOf={viewName}
        onRestore={restoreMainView}
        edgeFocus={
          focusReq?.target === "edge"
            ? { id: focusReq.id, seq: focusReq.seq }
            : null
        }
      />
    );

  // Each Hylla view runs as ONE instance while it is open anywhere, so moving
  // it between a sidebar and the main area keeps what the user was doing.
  const keptViews = compact
    ? null
    : FEATURE_KINDS.map((kind) => {
        const view = FEATURE_VIEW[kind];
        const here = isOpen(mainViews, view);
        if (!here && !(LIVE_IN_SIDEBAR[kind] && isViewShowing(view)))
          return null;
        const at = mainViews.order.indexOf(view);
        const actions = here ? (
          <MainViewActions
            name={VIEW_NAME[kind]}
            canMoveLeft={at > 0}
            canMoveRight={at < mainViews.order.length - 1}
            swapWith={mainViews.order
              .filter((id) => id !== view)
              .map((id) => ({ id, name: viewName(id) }))}
            onMinimize={() => minimizeMainView(view)}
            onMove={(by) => moveMainView(view, by)}
            onSwap={(other) => swapMainViews(view, other)}
            onDock={() => dockFeature(kind)}
          />
        ) : (
          <SidebarViewActions
            name={VIEW_NAME[kind]}
            onExpand={() => expandFeature(kind)}
          />
        );
        return (
          <KeptView key={kind} id={view}>
            <FeatureSurface
              kind={kind}
              actions={actions}
              focusKey={focusKeyFor(view, "view")}
              onCardOpenChange={
                kind === "kanban" ? setBoardCardOpen : undefined
              }
              onOpenFile={openCardFile}
            />
          </KeptView>
        );
      });

  const dockFor = (
    group: typeof sidebarGroups.primary,
    collapsedSize: number,
    startFolded = false,
  ): DockedSidebar => {
    // What the panel IS, once it has reported a size: a narrow window only
    // STARTS the sidebar folded, and the user can still unfold it.
    const folded =
      dockFolded[group.id] ?? (startFolded || group.activeView === null);
    return {
      id: `sidebar-${group.id}`,
      panelRef: group.panelRef,
      defaultSize: folded
        ? `${collapsedSize}px`
        : `${group.widthRef.current}px`,
      minPx: SIDEBAR_MIN_WIDTH,
      maxSize: `${SIDEBAR_MAX_WIDTH}px`,
      collapsedSize,
      onResize: (size) => {
        // Folded is what the group says it is: a window narrowing draws an
        // open sidebar narrower for a frame before its width is given back
        // (DL-606), and that is never a fold.
        const isFolded =
          group.panelRef.current?.isCollapsed() ??
          size.inPixels < SIDEBAR_MIN_WIDTH;
        if (!isFolded) drawnOpen.current[group.id] = true;
        setDockFolded((prev) =>
          prev[group.id] === isFolded
            ? prev
            : { ...prev, [group.id]: isFolded },
        );
      },
      // Only the person's own drag or key is their size: a width or a fold
      // the window, a restart or another panel caused is never written over
      // it (DL-606).
      onSizedByPerson: (size) => {
        const isFolded = sidebarFoldedByPerson(
          group.panelRef.current?.isCollapsed(),
          size.inPixels,
        );
        if (!isFolded) group.persistWidth(size.inPixels);
        group.persistCollapsed(isFolded);
      },
      wantedPx: () => group.widthRef.current,
      // Open as the person left it, so a fold the window forced is undone
      // once there is room (DL-606). A window too narrow for both sidebars
      // STARTS the second folded, by design; until it has been drawn open,
      // that start is not a fold to undo.
      openByPerson: () =>
        group.activeView !== null &&
        (!startFolded || drawnOpen.current[group.id] === true),
      content: (
        <SidebarDock
          label={group.label}
          side={group.side}
          panels={group.panels}
          ctx={sidebarCtx}
          activeView={group.activeView}
          onSelectView={(view) => {
            // The board's item goes to the board's home, as the phone's does:
            // a press on the board showing with a card open closes the card
            // and keeps the sidebar open. On a
            // board already home it folds the sidebar, as every item does.
            if (view === FEATURE_VIEW.kanban) {
              const showing = !folded && group.activeView === view;
              if (goBoardHome() && showing) return;
            }
            group.select(view);
          }}
          folded={folded}
          onUnfold={group.toggle}
        />
      ),
    };
  };

  // The primary sidebar folds to nothing because the header button brings it
  // back; the secondary keeps a clickable edge, which is its only way back.
  const primaryDock = dockFor(sidebarGroups.primary, 0);
  // A narrow window starts the second sidebar folded only where no layout was
  // saved: a saved one is the person's, and a relaunch shows it as they left
  // it (DL-576). Were the window too narrow for it, the layout folds it as
  // the window's fold and gives it back with room (DL-606).
  const secondaryDock = dockFor(
    sidebarGroups.secondary,
    FOLDED_EDGE_WIDTH,
    !bothSidebarsFit && savedLayout === null,
  );
  const dockedSidebars: readonly [DockedSidebar, DockedSidebar] =
    sidebarGroups.primary.side === "left"
      ? [primaryDock, secondaryDock]
      : [secondaryDock, primaryDock];

  const shell = (
    <ThemeProvider>
      <TooltipProvider>
        {/* Inside the phone frame, safe areas and the link banner already
            spend height; a full-viewport shell would push the status bar off
            the bottom in either orientation. */}
        <div className="relative flex h-screen flex-col overflow-hidden bg-background text-foreground [[data-phone-frame]_&]:h-full">
          {!zenMode && (
            <Header
              tabs={spaceTabs}
              activeId={activeId}
              onSelect={setActiveId}
              onNew={openNewTab}
              onNewBlock={openNewBlockTab}
              onNewPrivate={openNewPrivateTab}
              onNewPreview={() => openPreviewTab("")}
              onNewEditor={() => setNewEditorOpen(true)}
              onNewGitGraph={openGitGraphFromContext}
              onClose={handleClose}
              onPin={pinTab}
              onRename={handleRenameTab}
              onSetLaunch={setTabLaunch}
              onReorder={reorderTabByGap}
              onToggleSidebar={toggleSidebar}
              onOpenCommandPalette={() => openCommandPalette("commands")}
              onOpenGraph={openGraphFeature}
              onOpenSettings={() => void openSettingsWindow()}
              // For global things: beside the settings gear (DL-604).
              bell={
                <NotificationBell
                  onActivate={onActivateAgent}
                  onActivateLocal={onActivateLocalAgent}
                  onOpenElsewhere={onOpenNoticeElsewhere}
                />
              }
              spaceSwitcher={spaceSwitcher}
              onOpenSpaces={() => setSwitcherOpen(true)}
              searchTarget={searchTarget}
              searchRef={searchInlineRef}
              onOverrideLanguage={setOverrideLanguage}
              touch={compact}
            />
          )}

          <main className="relative flex min-h-0 flex-1 flex-col">
            <DisplacedView.Provider
              value={fullWidthCard ? FEATURE_VIEW.kanban : null}
            >
              <div
                ref={hiddenWorkspaceRow}
                className="flex min-h-0 flex-1 flex-col"
                inert={fullWidthCard}
                aria-hidden={fullWidthCard || undefined}
                style={fullWidthCard ? { visibility: "hidden" } : undefined}
              >
                <WorkspaceLayout
                  compact={compact}
                  drawerOpen={drawerOpen}
                  onDrawerOpenChange={setDrawerOpen}
                  docked={dockedSidebars}
                  // The phone gets ONE drawer listing every panel, never one per side.
                  drawer={
                    <PhoneDrawer
                      primary={sidebarGroups.primary}
                      secondary={sidebarGroups.secondary}
                      lead={
                        isPhoneBuild()
                          ? [
                              terminalsPanel({
                                terminals: tabs.filter(
                                  (t) => t.kind === "terminal",
                                ),
                                activeId,
                                onPick: closeDrawerAfter(jumpToTab),
                                onNew: closeDrawerAfter(openNewTab),
                                desktop: desktopSessions,
                                shells: TERMINAL_SHELLS,
                              }),
                            ]
                          : []
                      }
                      ctx={sidebarCtx}
                      pick={phoneDrawer.view}
                      onPick={phoneDrawer.pick}
                      onSelectView={cycleSidebarView}
                      footer={
                        isPhoneBuild() ? (
                          <PhoneDrawerFoot
                            filePath={activeFilePath ?? null}
                            onWorkspaceChange={handleWorkspaceChange}
                            hasComposer={hasComposer}
                            onOpenCommandPalette={closeDrawerAfter(() =>
                              openCommandPalette("commands"),
                            )}
                            onOpenSettings={closeDrawerAfter(
                              () => void openSettingsWindow(),
                            )}
                            bell={
                              <NotificationBell
                                touch
                                onActivate={onActivateAgent}
                                onActivateLocal={onActivateLocalAgent}
                                onOpenElsewhere={onOpenNoticeElsewhere}
                                onWent={() => setDrawerOpen(false)}
                              />
                            }
                          />
                        ) : undefined
                      }
                    />
                  }
                  workspace={withMainViews(
                    <div className="flex h-full min-h-0 flex-col">
                      {isPhoneBuild() && isTerminalTab ? (
                        <PhoneTerminalName name={activeName} />
                      ) : null}
                      <div className="relative min-h-0 flex-1">
                        <CardFileHome.Provider value={showBoard}>
                          <WorkspaceSurface
                            tabs={tabs}
                            activeId={activeId}
                            activeTab={activeTab}
                            registerTerminalHandle={registerTerminalHandle}
                            onSearchReady={handleSearchReady}
                            onCwd={handleTerminalCwd}
                            onExit={handleLeafExit}
                            onFocusLeaf={handleFocusLeaf}
                            onSplitSized={setSplitSizes}
                            registerEditorHandle={registerEditorHandle}
                            onEditorDirtyChange={handleEditorDirty}
                            onEditorCloseTab={disposeTab}
                            registerPreviewHandle={registerPreviewHandle}
                            onPreviewUrlChange={handlePreviewUrl}
                            onAiDiffAccept={(id) => respondToApproval(id, true)}
                            onAiDiffReject={(id) =>
                              respondToApproval(id, false)
                            }
                            onOpenCommitFile={openCommitFileDiffTab}
                            onGitHistorySearchHandle={setGitHistoryHandle}
                            onSetMarkdownView={setMarkdownView}
                            onOpenGraph={openGraphFeature}
                            onOpenTerminal={focusTerminalTab}
                            onOpenFile={openCardFile}
                          />
                        </CardFileHome.Provider>
                      </div>

                      <WorkspaceInputBar
                        isBlockTab={isBlockTab}
                        isTerminalTab={isTerminalTab}
                        activeLeafId={activeLeafId}
                        cwd={activeCwd}
                        home={home}
                        hasComposer={hasComposer}
                        panelOpen={panelOpen}
                        keysLoaded={keysLoaded}
                        onConnect={() => void openSettingsWindow("models")}
                      />
                    </div>,
                  )}
                />
              </div>
            </DisplacedView.Provider>
            {fullWidthCard && (
              <div
                ref={fullWidthCardHost}
                className="absolute inset-0"
                data-full-width-card=""
              >
                <ViewSlot id={FEATURE_VIEW.kanban} />
              </div>
            )}
            {keptViews}
            {hasComposer && miniPresence.mounted ? (
              <AiMiniWindow state={miniPresence.state} />
            ) : null}
            <div role="status" aria-live="polite" className="sr-only">
              {announcement}
            </div>
          </main>

          {/* The phone has no status strip (DL-559 item 2): only a terminal's
              own row, or an editor's Save, stands here. */}
          {!zenMode &&
          (!isPhoneBuild() || isTerminalTab || activeEditorDirty) ? (
            <StatusBar
              cwd={activeCwd}
              filePath={activeFilePath}
              home={home}
              onCd={sendCd}
              fallbackLabel={activeSessionName}
              showsFolder={isTerminalTab || activeFilePath !== null}
              onWorkspaceChange={handleWorkspaceChange}
              onOpenMini={openMini}
              hasComposer={hasComposer}
              privateActive={
                activeTab?.kind === "terminal" && activeTab.private === true
              }
              compact={compact}
              saveDirty={activeEditorDirty}
              onSave={saveActiveFile}
            />
          ) : null}

          {/* Phone chrome, keyed to the phone build and never to width: a
              narrow desktop window is still the desktop app. */}
          {isPhoneBuild() && !zenMode ? (
            <PhoneNav
              tabs={tabs}
              activeId={activeId}
              openFeature={openHyllaFeature}
              drawer={phoneDrawer}
              terminals={{
                terminals: tabs.filter((t) => t.kind === "terminal"),
                activeId,
                onPick: jumpToTab,
                onNew: openNewTab,
                desktop: desktopSessions,
                shells: TERMINAL_SHELLS,
              }}
              boardNews={boardNews}
            />
          ) : null}

          <AgentNotificationsBridge
            tabs={tabs}
            activeId={activeId}
            onActivate={onActivateAgent}
          />
          {/* One kept list, on the desktop and the phone alike. */}
          <BellBridge />
          {/* The desktop owns the shells and the choices; the phone hears by push. */}
          {isPhoneBuild() ? null : (
            <NoticesBridge
              tabs={tabs}
              activeId={activeId}
              onActivate={onActivateAgent}
              onShowTab={showTab}
              loadBoard={loadNoticeBoard}
            />
          )}
          {terminalCloseError !== null && (
            <div
              role="alert"
              className="border-destructive text-destructive border p-3"
            >
              {terminalCloseError}
            </div>
          )}
          <Toaster position="bottom-right" />
          <SettingsSheet />
          {/* The desktop answers phones; the phone build runs this App too. */}
          {isPhoneBuild() ? null : <PairApproval />}
          {/* Agents edit through the desktop's settings.db; the desktop asks. */}
          {isPhoneBuild() ? null : <GddTrustPrompt />}
          {/* An update quits the desktop without "Quit Hylla?"; it names who
              asked, and waits while any file is unsaved. */}
          {isPhoneBuild() ? null : (
            <UpdatingNotice
              dirtyEditors={
                tabs.filter((t) => t.kind === "editor" && t.dirty).length
              }
            />
          )}

          {hasComposer ? (
            <>
              <AgentRunBridge
                openAiDiffTab={openAiDiffTab}
                closeAiDiffTab={closeAiDiffTab}
              />
              <LocalAgentNotificationsBridge />
            </>
          ) : null}

          {askPresence.mounted ? (
            <SelectionAskAi
              state={askPresence.state}
              x={askPopup?.x ?? 0}
              y={askPopup?.y ?? 0}
              onAsk={onAskFromSelection}
              onDismiss={() => setAskPopup(null)}
            />
          ) : null}

          {switcherState && (
            <TabSwitcherHud tabs={spaceTabs} state={switcherState} />
          )}

          <CommandPalette
            open={commandPaletteOpen}
            onOpenChange={setCommandPaletteOpen}
            initialMode={paletteInitialMode}
            commandItems={commandPaletteItems}
            workspaceRoot={explorerRoot}
            onOpenContentHit={openContentHit}
            insertCommand={insertHistoryCommand}
          />

          <NewEditorDialog
            open={newEditorOpen}
            onOpenChange={setNewEditorOpen}
            rootPath={explorerRoot ?? home}
            onCreated={(path) => openFileTab(path)}
          />

          <RunWorkflowDialog
            open={runWorkflowOpen}
            onOpenChange={setRunWorkflowOpen}
            onShowBoard={() => {
              setRunWorkflowOpen(false);
              openHyllaFeature("kanban");
            }}
          />

          <CloseDialogs
            tabs={tabs}
            pendingCloseTab={pendingCloseTab}
            onCancelClose={cancelClose}
            onConfirmClose={revertAndClose}
            onSaveClose={saveAndClose}
            pendingTerminalCloseTab={pendingTerminalCloseTab}
            onCancelTerminalClose={cancelTerminalClose}
            onConfirmTerminalClose={confirmTerminalClose}
            pendingDeleteTabs={pendingDeleteTabs}
            onCancelDeleteClose={cancelDeleteClose}
            onConfirmDeleteClose={confirmDeleteClose}
            pendingAppClose={pendingAppClose}
            appCloseError={appCloseError}
            appCloseSaving={appCloseSaving}
            appCloseNotSaved={appCloseNotSaved}
            onCancelAppClose={cancelAppClose}
            onConfirmAppClose={confirmAppClose}
          />
        </div>
      </TooltipProvider>
    </ThemeProvider>
  );

  return <AiComposerProvider>{shell}</AiComposerProvider>;
}
