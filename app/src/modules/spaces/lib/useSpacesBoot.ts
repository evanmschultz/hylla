import { VIEW_NAME } from "@/lib/viewNames";
import { native } from "@/modules/ai/lib/native";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import type { Tab } from "@/modules/tabs";
import { sessionName } from "@/modules/tabs/lib/sessionName";
import { DEFAULT_SPACE_ID } from "@/modules/tabs/lib/useTabs";
import { savedPtys } from "@/modules/terminal/lib/keptTabs";
import { isLeaf, type PaneNode } from "@/modules/terminal/lib/panes";
import {
  bootShells,
  claimLiveShells,
  liveAtBoot,
  restoredLaunches,
} from "@/modules/terminal/lib/reattach";
import { refreshTerminalNames } from "@/modules/terminal/lib/terminalNames";
import {
  claimEndedShell,
  claimRestoredPty,
  claimRestoreLaunch,
} from "@/modules/terminal/lib/useTerminalSession";
import { parseWorkspaceScopeKey, type WorkspaceEnv } from "@/modules/workspace";
import { useEffect, useRef } from "react";
import { activeSpaceEnv, freshTabCwd } from "./activeSpace";
import {
  freshTerminalTab,
  hydrateTabs,
  type ReattachDesktopSession,
  type SerializedTab,
} from "./serialize";
import { loadAll, type SpaceMeta, saveActiveId, saveSpacesList } from "./store";
import { useSpaces } from "./useSpaces";

type Params = {
  ready: boolean;
  launchCwd: string | null;
  home: string | null;
  allocId: () => number;
  replaceTabs: (tabs: Tab[], activeId: number) => void;
  markBooted: () => void;
  setActiveSpaceForNewTabs: (id: string) => void;
  adoptWorkspaceEnv: (env: WorkspaceEnv) => Promise<string | null>;
  reattachDesktopSession?: ReattachDesktopSession;
};

/**
 * A tab for each live shell no restored leaf took, so a shell is never lost:
 * one opened moments before a crash, or started from a phone, has no saved
 * tab yet. Each is named as the terminal service names it, the name the
 * phone shows too, and its leaf takes the shell over when first shown.
 */
async function recoveredTabs(
  spaceId: string,
  claimed: Iterable<number>,
  allocId: () => number,
): Promise<Tab[]> {
  // The phone holds no desktop shells.
  if (isPhoneBuild()) return [];
  const taken = new Set(claimed);
  const unclaimed = [...liveAtBoot()]
    .filter((pty) => !taken.has(pty))
    .sort((a, b) => a - b);
  if (unclaimed.length > 0) await refreshTerminalNames();
  const out: Tab[] = [];
  for (const pty of unclaimed) {
    const tab = freshTerminalTab(spaceId, null, allocId);
    const leafId = tab.activeLeafId;
    claimRestoredPty(leafId, pty);
    out.push({
      ...tab,
      title: sessionName(pty),
      paneTree: { kind: "leaf", id: leafId, pty },
    });
  }
  return out;
}

/**
 * What a space shows when it would otherwise be empty. The desktop opens a
 * shell there; the phone never owns one (DL-645 item 1), so it opens the
 * board, and a terminal starts on the computer only when the person asks.
 */
function emptySpaceTab(
  spaceId: string,
  cwd: string | null,
  allocId: () => number,
): Tab {
  if (!isPhoneBuild()) return freshTerminalTab(spaceId, cwd, allocId);
  return {
    id: allocId(),
    kind: "kanban",
    spaceId,
    cold: true,
    title: VIEW_NAME.kanban,
  };
}

/**
 * Every space's saved tabs. A desktop shell saved in two spaces comes back
 * once: in the space being opened if it is there, since that is the copy the
 * reader left on screen, else in the first space that holds it.
 */
export function hydrateSpaces(
  spaces: readonly SpaceMeta[],
  states: ReadonlyMap<string, { tabs: SerializedTab[] }>,
  activeId: string | null,
  allocId: () => number,
  reattach?: ReattachDesktopSession,
): Tab[] {
  const bySpace = new Map<string, Tab[]>();
  const kept: Tab[] = [];
  const first = spaces.filter((s) => s.id === activeId);
  const rest = spaces.filter((s) => s.id !== activeId);
  for (const space of [...first, ...rest]) {
    const st = states.get(space.id);
    if (!st) continue;
    const tabs = hydrateTabs(st.tabs, space.id, allocId, reattach, kept);
    bySpace.set(space.id, tabs);
    kept.push(...tabs);
  }
  // Back in the spaces' own order, which is the order they are listed in.
  return spaces.flatMap((space) => bySpace.get(space.id) ?? []);
}

function uniqueCwds(tabs: Tab[]): string[] {
  const set = new Set<string>();
  const walk = (n: PaneNode) => {
    if (isLeaf(n)) {
      if (n.cwd) set.add(n.cwd);
      return;
    }
    for (const c of n.children) walk(c);
  };
  for (const t of tabs) if (t.kind === "terminal") walk(t.paneTree);
  return [...set];
}

export function useSpacesBoot({
  ready,
  launchCwd,
  home,
  allocId,
  replaceTabs,
  markBooted,
  setActiveSpaceForNewTabs,
  adoptWorkspaceEnv,
  reattachDesktopSession,
}: Params) {
  const done = useRef(false);

  useEffect(() => {
    if (!ready || done.current) return;
    done.current = true;

    void (async () => {
      try {
        const { spaces, activeId, states } = await loadAll();

        if (spaces.length === 0) {
          const root = launchCwd ?? home ?? null;
          // Hydrate prefs before reading the saved workspace env.
          await usePreferencesStore
            .getState()
            .init()
            .catch(() => {});
          const meta: SpaceMeta = {
            id: DEFAULT_SPACE_ID,
            name: "Default",
            root,
            env: parseWorkspaceScopeKey(
              usePreferencesStore.getState().defaultWorkspaceEnv,
            ),
            createdAt: Date.now(),
            updatedAt: Date.now(),
          };
          await saveSpacesList([meta]);
          await saveActiveId(DEFAULT_SPACE_ID);
          setActiveSpaceForNewTabs(DEFAULT_SPACE_ID);
          useSpaces.getState().hydrate([meta], DEFAULT_SPACE_ID);
          const recovered = await recoveredTabs(DEFAULT_SPACE_ID, [], allocId);
          if (recovered.length > 0) replaceTabs(recovered, recovered[0].id);
          return;
        }

        const hydrated = hydrateSpaces(
          spaces,
          states,
          activeId,
          allocId,
          reattachDesktopSession,
        );
        const {
          tabs: restored,
          claims,
          ended,
        } = claimLiveShells(hydrated, bootShells());
        for (const [leafId, ptyId] of claims) claimRestoredPty(leafId, ptyId);
        const named = savedPtys(restored);
        for (const [leafId, notice] of ended)
          claimEndedShell(leafId, notice, named.get(leafId));
        for (const [leafId, cmd] of restoredLaunches(restored)) {
          claimRestoreLaunch(leafId, cmd);
        }

        const active =
          activeId && spaces.some((s) => s.id === activeId)
            ? activeId
            : spaces[0].id;
        setActiveSpaceForNewTabs(active);
        restored.push(
          ...(await recoveredTabs(active, claims.values(), allocId)),
        );

        // Apply the space's env+home before the fresh-tab fallback and spawns
        // below; env is set synchronously so cwd resolution picks WSL vs local.
        const env = activeSpaceEnv(spaces, active);
        const restoredHome = await adoptWorkspaceEnv(env);

        // Active space must never be empty, else its tab list shows nothing.
        if (!restored.some((t) => t.spaceId === active)) {
          const cwd = freshTabCwd(env, restoredHome, launchCwd, home);
          restored.push(emptySpaceTab(active, cwd, allocId));
        }

        await Promise.allSettled(
          uniqueCwds(restored).map((cwd) => native.workspaceAuthorize(cwd)),
        );

        const initialActiveIndex: Record<string, number> = {};
        for (const [id, st] of states)
          initialActiveIndex[id] = st.activeTabIndex;
        useSpaces.getState().hydrate(spaces, active, initialActiveIndex);

        const inActive = restored.filter((t) => t.spaceId === active);
        const idx = states.get(active)?.activeTabIndex ?? 0;
        const activeTab = inActive[idx] ?? inActive[0] ?? restored[0];
        replaceTabs(restored, activeTab.id);
      } catch (e) {
        console.error("[hylla] spaces boot failed:", e);
      } finally {
        markBooted();
      }
    })();
  }, [
    ready,
    launchCwd,
    home,
    allocId,
    replaceTabs,
    markBooted,
    setActiveSpaceForNewTabs,
    adoptWorkspaceEnv,
    reattachDesktopSession,
  ]);
}
