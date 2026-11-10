/**
 * What the demo keeps while its frame is unloaded. Storage follows the origin,
 * so another build may have left anything here: every value is checked on the
 * way in, and a bad one only falls back to where the shot starts.
 */

import { LOCAL_KEYS, removeLocal } from "@/lib/storageNames";
import { DEMO_APPLETS, pathTo, projectOf, STANDALONE_APPLET } from "./fixture";
import { PANELS, type Panel, type Scene } from "./scene";

const PREFIX = "hylla-demo-";
const STATE_KEY = `${PREFIX}state`;
const THEME_KEY = `${PREFIX}theme`;

export type Kept = {
  selection: string;
  panel: Panel;
  /** Applet ids pinned, per project id. */
  pins: Record<string, string[]>;
  /** Whether a project's cards may link to other projects' cards. */
  links: Record<string, boolean>;
};

type ThemeMode = "light" | "dark" | "system";

function isBranch(value: unknown): value is string {
  if (typeof value !== "string") return false;
  const path = pathTo(value);
  return path[path.length - 1]?.kind === "branch";
}

function isProject(id: string): boolean {
  const path = pathTo(id);
  return path[path.length - 1]?.kind === "project";
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function readPins(value: unknown): Kept["pins"] {
  if (!isRecord(value)) return {};
  const known = new Set(DEMO_APPLETS.map((a) => a.id));
  const pins: Kept["pins"] = {};
  for (const [project, ids] of Object.entries(value)) {
    if (!isProject(project) || !Array.isArray(ids)) continue;
    pins[project] = [...new Set(ids.filter((id) => known.has(id)))];
  }
  return pins;
}

function readLinks(value: unknown): Kept["links"] {
  if (!isRecord(value)) return {};
  const links: Kept["links"] = {};
  for (const [project, on] of Object.entries(value)) {
    if (isProject(project) && typeof on === "boolean") links[project] = on;
  }
  return links;
}

function savedState(): unknown {
  try {
    return JSON.parse(localStorage.getItem(STATE_KEY) ?? "null");
  } catch {
    // Unreadable storage or a value that is not JSON is the same as none.
    return null;
  }
}

function readKept(): Partial<Kept> {
  const saved = savedState();
  if (!isRecord(saved)) return {};
  const panel = PANELS.find((p) => p === saved.panel);
  return {
    ...(isBranch(saved.selection) ? { selection: saved.selection } : {}),
    ...(panel ? { panel } : {}),
    pins: readPins(saved.pins),
    links: readLinks(saved.links),
  };
}

/**
 * Where a page starts: a query names a shot, so it wins and nothing saved
 * applies; with no query, what was saved comes back over the first shot.
 */
export function startOf(scene: Scene): Kept {
  const { shot } = scene;
  const owner = projectOf(shot.selection).id;
  const start: Kept = {
    selection: shot.selection,
    panel: shot.panel,
    pins: shot.pinned ? { [owner]: [STANDALONE_APPLET.id] } : {},
    links: shot.linksAllowed ? { [owner]: true } : {},
  };
  return scene.named ? start : { ...start, ...readKept() };
}

export function writeKept(kept: Kept): void {
  try {
    localStorage.setItem(STATE_KEY, JSON.stringify(kept));
  } catch {
    // A frame with no storage still works; it only forgets when it unloads.
  }
}

/** The theme mode the app's settings saved, or null when none or a bad one. */
export function readThemeMode(): ThemeMode | null {
  try {
    const saved = localStorage.getItem(THEME_KEY);
    return saved === "light" || saved === "dark" || saved === "system"
      ? saved
      : null;
  } catch {
    return null;
  }
}

export function writeThemeMode(mode: unknown): void {
  try {
    localStorage.setItem(THEME_KEY, String(mode));
  } catch {
    // As above: only forgotten on unload.
  }
}

/** Everything the demo or the product wrote for it, and no one else's keys. */
export function clearKept(): void {
  try {
    for (const key of [
      LOCAL_KEYS.themeMode,
      LOCAL_KEYS.themeId,
      LOCAL_KEYS.themeRecord,
      LOCAL_KEYS.miniWindowGeometry,
    ]) {
      removeLocal(key);
    }
    const ours = Array.from({ length: localStorage.length }, (_, i) =>
      localStorage.key(i),
    ).filter((k): k is string => k?.startsWith(PREFIX) ?? false);
    for (const key of ours) localStorage.removeItem(key);
  } catch {
    // Storage that cannot be read holds nothing to clear.
  }
}
