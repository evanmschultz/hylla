import {
  type RefObject,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import type { PanelImperativeHandle } from "react-resizable-panels";
import {
  chooseView,
  chosenView,
  saveSidebar,
  saveSize,
  seedChosen,
  seedSidebar,
  seedSize,
  workbenchBoot,
} from "../workbench/store";
import {
  movePanel,
  otherSide,
  type ResolvedLayout,
  readLegacySidebarWidth,
  readSidebarLayout,
  resolveSidebarLayout,
  SIDEBAR_GROUP_LABEL,
  type SidebarPanelSeed,
} from "./layout";
import {
  SIDEBAR_GROUP_IDS,
  type SidebarGroupId,
  type SidebarLayout,
  type SidebarPanel,
  type SidebarSide,
  type SidebarViewId,
} from "./types";

export const SIDEBAR_MIN_WIDTH = 220;
/**
 * Where the person has set no width, a sidebar opens at the narrowest it can
 * be dragged before it folds, leaving the workspace the most room (DL-615).
 */
export const SIDEBAR_DEFAULT_WIDTH = SIDEBAR_MIN_WIDTH;
export const SIDEBAR_MAX_WIDTH = 480;

/** The panel knows its fold state; pixel rounding is only a missing-ref fallback. */
export function sidebarFoldedByPerson(
  collapsed: boolean | undefined,
  inPixels: number,
): boolean {
  return collapsed ?? Math.round(inPixels) < SIDEBAR_MIN_WIDTH;
}

function clampSidebarWidth(width: number): number {
  return Math.min(
    SIDEBAR_MAX_WIDTH,
    Math.max(SIDEBAR_MIN_WIDTH, Math.round(width)),
  );
}

/** The saved row first; with none, what the pre-settings.db app left behind. */
function startingLayout(panels: readonly SidebarPanelSeed[]): ResolvedLayout {
  const row = workbenchBoot().row;
  if (row === null) return readSidebarLayout(panels);
  return resolveSidebarLayout(
    {
      primarySide: row.primarySide,
      groups: {
        primary: row.regions.primary,
        secondary: row.regions.secondary,
      },
      active: row.active,
    },
    panels,
  );
}

function startingWidth(group: SidebarGroupId): number {
  const row = workbenchBoot().row;
  const stored = row ? row.sizes[group] : readLegacySidebarWidth(group);
  return typeof stored === "number" && Number.isFinite(stored)
    ? clampSidebarWidth(stored)
    : SIDEBAR_DEFAULT_WIDTH;
}

export type SidebarGroupHandle<Ctx> = {
  id: SidebarGroupId;
  label: string;
  side: SidebarSide;
  panels: SidebarPanel<Ctx>[];
  activeView: SidebarViewId | null;
  panelRef: RefObject<PanelImperativeHandle | null>;
  widthRef: RefObject<number>;
  initialCollapsed: boolean;
  /** Click a showing panel to fold that sidebar; click another to switch. */
  select: (view: SidebarViewId) => void;
  toggle: () => void;
  persistWidth: (next: number) => void;
  persistCollapsed: (collapsed: boolean) => void;
};

type FocusableExplorer = {
  focus: () => void;
  isFocused: () => boolean;
};

/**
 * Sidebar state IS the declaration: which panels, which sidebar, which side.
 * The registry only answers what a panel is, never where it goes.
 */
export function useSidebarLayout<Ctx>(
  panels: readonly SidebarPanel<Ctx>[],
  explorerRef: RefObject<FocusableExplorer | null>,
) {
  const [initial] = useState(() => {
    const start = startingLayout(panels);
    seedSidebar(start.layout);
    // A row saved with a choice keeps it; otherwise the showing view is the choice.
    for (const group of SIDEBAR_GROUP_IDS) {
      const showing = start.layout.active[group];
      if (showing !== null) seedChosen(group, showing);
    }
    return start;
  });
  useEffect(() => {
    if (initial.dropped.length > 0) {
      console.warn(
        `sidebar: dropped declared panel id(s) no registry row answers: ${initial.dropped.join(", ")}`,
      );
    }
  }, [initial.dropped]);

  const [layout, setLayoutState] = useState<SidebarLayout>(initial.layout);
  const explorerReturnFocusRef = useRef<HTMLElement | null>(null);

  const primaryRef = useRef<PanelImperativeHandle | null>(null);
  const secondaryRef = useRef<PanelImperativeHandle | null>(null);
  const [startWidths] = useState(() => {
    const w = {
      primary: startingWidth("primary"),
      secondary: startingWidth("secondary"),
    };
    seedSize("primary", w.primary);
    seedSize("secondary", w.secondary);
    return w;
  });
  const primaryWidth = useRef(startWidths.primary);
  const secondaryWidth = useRef(startWidths.secondary);
  // Held in a ref so every callback below can depend on ONE stable object
  // rather than a fresh literal each render.
  const refs = useRef<
    Record<SidebarGroupId, RefObject<PanelImperativeHandle | null>>
  >({ primary: primaryRef, secondary: secondaryRef }).current;
  const widths = useRef<Record<SidebarGroupId, RefObject<number>>>({
    primary: primaryWidth,
    secondary: secondaryWidth,
  }).current;
  const [initialCollapsed] = useState<Record<SidebarGroupId, boolean>>({
    primary: initial.layout.active.primary === null,
    secondary: initial.layout.active.secondary === null,
  });

  const setLayout = useCallback((next: SidebarLayout) => {
    setLayoutState(next);
    saveSidebar(next);
  }, []);

  /**
   * What an unfolding sidebar shows: the view last chosen in it, kept in the
   * saved row so it outlives a fold and a relaunch, while it still holds it;
   * never the first in its rail when a choice is known.
   */
  const unfoldTo = useCallback(
    (prev: SidebarLayout, group: SidebarGroupId): SidebarViewId | null => {
      const last = chosenView(group);
      return last !== null && prev.groups[group].includes(last)
        ? last
        : (prev.groups[group][0] ?? null);
    },
    [],
  );

  const setActive = useCallback(
    (group: SidebarGroupId, view: SidebarViewId | null) => {
      if (view !== null) chooseView(group, view);
      setLayoutState((prev) => {
        const next = { ...prev, active: { ...prev.active, [group]: view } };
        saveSidebar(next);
        return next;
      });
    },
    [],
  );

  const groupOf = useCallback(
    (view: SidebarViewId): SidebarGroupId | null =>
      SIDEBAR_GROUP_IDS.find((g) => layout.groups[g].includes(view)) ?? null,
    [layout],
  );

  const isCollapsed = useCallback(
    (group: SidebarGroupId): boolean => {
      const panel = refs[group].current;
      // Not a size test: a sidebar folded to its clickable edge is collapsed
      // at a non-zero width.
      return panel ? panel.isCollapsed() : false;
    },
    [refs],
  );

  const expand = useCallback(
    (group: SidebarGroupId) => {
      const panel = refs[group].current;
      if (!panel) return;
      if (panel.isCollapsed()) panel.expand();
      // A window too narrow for both: the layout keeps this one folded, so
      // the press would do nothing. The other folds to make the room, still
      // the person's choice, and comes back when the window has room
      // (`giveBack`).
      const other = refs[group === "primary" ? "secondary" : "primary"].current;
      if (panel.isCollapsed() && other && !other.isCollapsed()) {
        other.collapse();
        panel.expand();
      }
      panel.resize(`${widths[group].current}px`);
      if (panel.isCollapsed())
        console.warn(`sidebar: ${group} did not unfold`, panel.getSize());
    },
    [refs, widths],
  );

  /** Click the showing panel to fold; click another to switch to it. */
  const selectView = useCallback(
    (group: SidebarGroupId, view: SidebarViewId) => {
      if (isCollapsed(group)) {
        expand(group);
        setActive(group, view);
        return;
      }
      if (layout.active[group] === view) {
        refs[group].current?.collapse();
        setActive(group, null);
        return;
      }
      setActive(group, view);
    },
    [expand, isCollapsed, layout, setActive, refs],
  );

  const toggleGroup = useCallback(
    (group: SidebarGroupId) => {
      if (isCollapsed(group)) {
        expand(group);
        if (layout.active[group] === null) {
          setActive(group, unfoldTo(layout, group));
        } else {
          // Shown folded only because a narrow window started it so: the
          // layout did not change, but the person has now chosen it open, so
          // it is saved, and a relaunch shows it open (DL-576).
          saveSidebar(layout);
        }
        return;
      }
      refs[group].current?.collapse();
      setActive(group, null);
    },
    [expand, isCollapsed, layout, setActive, refs, unfoldTo],
  );

  const persistWidth = useCallback(
    (group: SidebarGroupId, next: number) => {
      widths[group].current = next;
      saveSize(group, next);
    },
    [widths],
  );

  const persistCollapsed = useCallback(
    (group: SidebarGroupId, collapsed: boolean) => {
      setLayoutState((prev) => {
        const already = prev.active[group] === null;
        if (already === collapsed) return prev;
        const next = {
          ...prev,
          active: {
            ...prev.active,
            [group]: collapsed ? null : unfoldTo(prev, group),
          },
        };
        saveSidebar(next);
        return next;
      });
    },
    [unfoldTo],
  );

  const byId = useMemo(() => new Map(panels.map((p) => [p.id, p])), [panels]);

  const groups = useMemo(() => {
    const build = (group: SidebarGroupId): SidebarGroupHandle<Ctx> => ({
      id: group,
      label: SIDEBAR_GROUP_LABEL[group],
      side:
        group === "primary"
          ? layout.primarySide
          : otherSide(layout.primarySide),
      panels: layout.groups[group]
        .map((id) => byId.get(id))
        .filter((p): p is SidebarPanel<Ctx> => p !== undefined),
      activeView: layout.active[group],
      panelRef: refs[group],
      widthRef: widths[group],
      initialCollapsed: initialCollapsed[group],
      select: (view) => selectView(group, view),
      toggle: () => toggleGroup(group),
      persistWidth: (next) => persistWidth(group, next),
      persistCollapsed: (collapsed) => persistCollapsed(group, collapsed),
    });
    return {
      primary: build("primary"),
      secondary: build("secondary"),
    };
  }, [
    byId,
    initialCollapsed,
    layout,
    persistCollapsed,
    persistWidth,
    selectView,
    toggleGroup,
    widths,
    refs,
  ]);

  /** True while `view` is the showing panel of whichever sidebar holds it. */
  const isViewShowing = useCallback(
    (view: SidebarViewId) =>
      SIDEBAR_GROUP_IDS.some((g) => layout.active[g] === view),
    [layout],
  );

  /** Shows `view` wherever it lives, unfolding that sidebar if it is folded. */
  const cycleView = useCallback(
    (view: SidebarViewId) => {
      const group = groupOf(view);
      if (!group) return;
      selectView(group, view);
    },
    [groupOf, selectView],
  );

  /** Shows `view` in its sidebar, unfolding it. Never folds, unlike a rail click. */
  const showView = useCallback(
    (view: SidebarViewId) => {
      const group = groupOf(view);
      if (!group) return;
      if (isCollapsed(group)) expand(group);
      setActive(group, view);
    },
    [expand, groupOf, isCollapsed, setActive],
  );

  /** Folds whichever sidebar holds `view`. */
  const foldView = useCallback(
    (view: SidebarViewId) => {
      const group = groupOf(view);
      if (!group || isCollapsed(group)) return;
      refs[group].current?.collapse();
      setActive(group, null);
    },
    [groupOf, isCollapsed, refs, setActive],
  );

  const moveViewToGroup = useCallback(
    (view: SidebarViewId, to: SidebarGroupId, index?: number) => {
      setLayout(movePanel(layout, view, to, index));
    },
    [layout, setLayout],
  );

  const swapSides = useCallback(() => {
    setLayout({ ...layout, primarySide: otherSide(layout.primarySide) });
  }, [layout, setLayout]);

  const toggleExplorerFocus = useCallback(() => {
    const explorer = explorerRef.current;
    const group = groupOf("explorer");
    if (!group) return;
    const collapsed = isCollapsed(group);
    if (layout.active[group] !== "explorer" || collapsed) {
      if (collapsed) expand(group);
      setActive(group, "explorer");
      const active = document.activeElement;
      explorerReturnFocusRef.current =
        active instanceof HTMLElement && active !== document.body
          ? active
          : null;
      requestAnimationFrame(() => explorerRef.current?.focus());
      return;
    }
    if (!explorer) return;
    if (explorer.isFocused()) {
      const target = explorerReturnFocusRef.current;
      explorerReturnFocusRef.current = null;
      if (target && document.body.contains(target)) target.focus();
      else (document.activeElement as HTMLElement | null)?.blur?.();
      return;
    }
    const active = document.activeElement;
    explorerReturnFocusRef.current =
      active instanceof HTMLElement && active !== document.body ? active : null;
    explorer.focus();
  }, [expand, explorerRef, groupOf, isCollapsed, layout, setActive]);

  return {
    layout,
    groups,
    isViewShowing,
    cycleView,
    showView,
    foldView,
    moveViewToGroup,
    swapSides,
    toggleExplorerFocus,
  };
}
