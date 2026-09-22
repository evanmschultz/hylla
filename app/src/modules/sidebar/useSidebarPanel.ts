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
  movePanel,
  otherSide,
  readSidebarLayout,
  SIDEBAR_GROUP_LABEL,
  writeSidebarLayout,
} from "./layout";
import {
  SIDEBAR_GROUP_IDS,
  type SidebarGroupId,
  type SidebarLayout,
  type SidebarPanel,
  type SidebarSide,
  type SidebarViewId,
} from "./types";

export const SIDEBAR_DEFAULT_WIDTH = 260;
export const SIDEBAR_MIN_WIDTH = 220;
export const SIDEBAR_MAX_WIDTH = 480;

const WIDTH_KEY: Record<SidebarGroupId, string> = {
  primary: "terax.sidebar.width",
  secondary: "terax.sidebar.width.secondary",
};

function clampSidebarWidth(width: number): number {
  return Math.min(
    SIDEBAR_MAX_WIDTH,
    Math.max(SIDEBAR_MIN_WIDTH, Math.round(width)),
  );
}

function readSidebarWidth(group: SidebarGroupId): number {
  try {
    const stored = window.localStorage.getItem(WIDTH_KEY[group]);
    const parsed = stored ? Number.parseInt(stored, 10) : NaN;
    return Number.isFinite(parsed)
      ? clampSidebarWidth(parsed)
      : SIDEBAR_DEFAULT_WIDTH;
  } catch {
    return SIDEBAR_DEFAULT_WIDTH;
  }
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
  const [initial] = useState(() => readSidebarLayout(panels));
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
  const primaryWidth = useRef(readSidebarWidth("primary"));
  const secondaryWidth = useRef(readSidebarWidth("secondary"));
  const widthWriteTimers = useRef<Record<SidebarGroupId, number>>({
    primary: 0,
    secondary: 0,
  });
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
    writeSidebarLayout(next);
  }, []);

  const setActive = useCallback(
    (group: SidebarGroupId, view: SidebarViewId | null) => {
      setLayoutState((prev) => {
        const next = { ...prev, active: { ...prev.active, [group]: view } };
        writeSidebarLayout(next);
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
      return panel ? panel.getSize().asPercentage <= 0 : false;
    },
    [refs],
  );

  const expand = useCallback(
    (group: SidebarGroupId) => {
      refs[group].current?.resize(`${widths[group].current}px`);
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
          setActive(group, layout.groups[group][0] ?? null);
        }
        return;
      }
      refs[group].current?.collapse();
      setActive(group, null);
    },
    [expand, isCollapsed, layout, setActive, refs],
  );

  const persistWidth = useCallback(
    (group: SidebarGroupId, next: number) => {
      widths[group].current = next;
      const timers = widthWriteTimers.current;
      if (timers[group]) window.clearTimeout(timers[group]);
      timers[group] = window.setTimeout(() => {
        timers[group] = 0;
        try {
          window.localStorage.setItem(WIDTH_KEY[group], String(next));
        } catch {
          // storage may fail in private mode
        }
      }, 200);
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
            [group]: collapsed ? null : (prev.groups[group][0] ?? null),
          },
        };
        writeSidebarLayout(next);
        return next;
      });
    },
    [],
  );

  useEffect(() => {
    const timers = widthWriteTimers.current;
    return () => {
      for (const group of SIDEBAR_GROUP_IDS) {
        if (timers[group]) window.clearTimeout(timers[group]);
      }
    };
  }, []);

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
    moveViewToGroup,
    swapSides,
    toggleExplorerFocus,
  };
}
