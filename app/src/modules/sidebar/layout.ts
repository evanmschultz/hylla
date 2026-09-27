import {
  SIDEBAR_GROUP_IDS,
  type SidebarGroupId,
  type SidebarLayout,
  type SidebarSide,
  type SidebarViewId,
} from "./types";

/** All the declaration needs of a registry row: who it is, where it seeds. */
export type SidebarPanelSeed = {
  id: SidebarViewId;
  group: SidebarGroupId;
};

/**
 * Where the sidebar layout lived before settings.db, under the forked app's
 * names. Read once, to import it; removed once the import is saved.
 */
export const LEGACY_SIDEBAR_LAYOUT_KEY = "terax.sidebar.layout";
/** Pre-two-sidebar key. Its value becomes the primary sidebar's showing panel. */
const LEGACY_VIEW_KEY = "terax.sidebar.view";
const LEGACY_COLLAPSED_KEY = "terax.sidebar.collapsed";
export const LEGACY_SIDEBAR_WIDTH_KEY = {
  primary: "terax.sidebar.width",
  secondary: "terax.sidebar.width.secondary",
} as const;

export const LEGACY_LAYOUT_KEYS: readonly string[] = [
  LEGACY_SIDEBAR_LAYOUT_KEY,
  LEGACY_VIEW_KEY,
  LEGACY_COLLAPSED_KEY,
  LEGACY_SIDEBAR_WIDTH_KEY.primary,
  LEGACY_SIDEBAR_WIDTH_KEY.secondary,
];

/** Accessible name per sidebar. Two unnamed landmarks are indistinguishable. */
export const SIDEBAR_GROUP_LABEL: Record<SidebarGroupId, string> = {
  primary: "Workspace",
  secondary: "Hylla",
};

function isSide(value: unknown): value is SidebarSide {
  return value === "left" || value === "right";
}

function stringList(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((v) => typeof v === "string") : [];
}

export type ResolvedLayout = {
  layout: SidebarLayout;
  /** Declared ids no registry row answers. Reported, never fatal. */
  dropped: SidebarViewId[];
};

/**
 * The declaration decides; the registry only answers what a panel IS.
 *
 * An id nobody registers is dropped, so a panel can leave with its definition.
 * A registered panel the declaration never mentions lands in its seed group, so
 * adding a registry row is the whole job of adding a panel.
 */
export function resolveSidebarLayout(
  stored: unknown,
  panels: readonly SidebarPanelSeed[],
): ResolvedLayout {
  const known = new Map(panels.map((p) => [p.id, p]));
  const raw = (stored ?? {}) as Partial<SidebarLayout>;
  const rawGroups = (raw.groups ?? {}) as Partial<Record<string, unknown>>;
  const rawActive = (raw.active ?? {}) as Partial<Record<string, unknown>>;

  const dropped: SidebarViewId[] = [];
  const placed = new Set<SidebarViewId>();
  const groups = {} as Record<SidebarGroupId, SidebarViewId[]>;

  for (const group of SIDEBAR_GROUP_IDS) {
    groups[group] = [];
    for (const id of stringList(rawGroups[group])) {
      if (placed.has(id)) continue;
      if (!known.has(id)) {
        dropped.push(id);
        continue;
      }
      placed.add(id);
      groups[group].push(id);
    }
  }

  for (const panel of panels) {
    if (placed.has(panel.id)) continue;
    placed.add(panel.id);
    groups[panel.group].push(panel.id);
  }

  const active = {} as Record<SidebarGroupId, SidebarViewId | null>;
  for (const group of SIDEBAR_GROUP_IDS) {
    const declared = rawActive[group];
    // Explicit null is FOLDED and is kept; absent means "not declared yet".
    if (declared === null) {
      active[group] = null;
      continue;
    }
    active[group] =
      typeof declared === "string" && groups[group].includes(declared)
        ? declared
        : (groups[group][0] ?? null);
  }

  return {
    layout: {
      primarySide: isSide(raw.primarySide) ? raw.primarySide : "left",
      groups,
      active,
    },
    dropped,
  };
}

/** The other sidebar's side. Never both on one side. */
export function otherSide(side: SidebarSide): SidebarSide {
  return side === "left" ? "right" : "left";
}

/** Moves a panel to `to`, at `index` when given, and never leaves a duplicate. */
export function movePanel(
  layout: SidebarLayout,
  id: SidebarViewId,
  to: SidebarGroupId,
  index?: number,
): SidebarLayout {
  const groups = {} as Record<SidebarGroupId, SidebarViewId[]>;
  for (const group of SIDEBAR_GROUP_IDS) {
    groups[group] = layout.groups[group].filter((p) => p !== id);
  }
  const target = groups[to];
  const at =
    index === undefined
      ? target.length
      : Math.max(0, Math.min(index, target.length));
  target.splice(at, 0, id);

  const active = { ...layout.active };
  for (const group of SIDEBAR_GROUP_IDS) {
    if (active[group] === id && group !== to) {
      active[group] = groups[group][0] ?? null;
    }
  }
  active[to] = id;
  return { ...layout, groups, active };
}

function readJson(key: string): unknown {
  try {
    const stored = window.localStorage.getItem(key);
    return stored ? JSON.parse(stored) : undefined;
  } catch {
    return undefined;
  }
}

/**
 * Reads the declaration, migrating the single-sidebar key when no declaration
 * exists yet, so nobody loses the panel they had open.
 */
export function readSidebarLayout(
  panels: readonly SidebarPanelSeed[],
): ResolvedLayout {
  const stored = readJson(LEGACY_SIDEBAR_LAYOUT_KEY);
  if (stored !== undefined) return resolveSidebarLayout(stored, panels);

  let legacyView: string | null = null;
  let legacyFolded = false;
  try {
    legacyView = window.localStorage.getItem(LEGACY_VIEW_KEY);
    legacyFolded = window.localStorage.getItem(LEGACY_COLLAPSED_KEY) === "1";
  } catch {
    legacyView = null;
  }
  if (legacyView === null && !legacyFolded) {
    return resolveSidebarLayout({}, panels);
  }
  return resolveSidebarLayout(
    { active: { primary: legacyFolded ? null : legacyView } },
    panels,
  );
}

/** A width the pre-settings.db app stored, or `null` when it stored none. */
export function readLegacySidebarWidth(group: SidebarGroupId): number | null {
  try {
    const stored = window.localStorage.getItem(LEGACY_SIDEBAR_WIDTH_KEY[group]);
    const parsed = stored ? Number.parseInt(stored, 10) : Number.NaN;
    return Number.isFinite(parsed) ? parsed : null;
  } catch {
    return null;
  }
}
