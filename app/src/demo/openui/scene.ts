/**
 * Which picture the DEMO page draws, read from its URL. Each shot names one
 * spec point and one state; the device and orientation come beside it.
 */

import { NESTED_SELECTION, SIBLING_SELECTION } from "./fixture";

export type Device = "desktop" | "iphone" | "ipad";
export type Orient = "landscape" | "portrait" | "compact";

/** The sidebar panel showing, by its rail id. */
export type Panel = "explorer" | "source-control" | "terminals" | "applets";

export type Shot = {
  point: 1 | 2 | 3 | 4 | 5 | 6 | 7;
  state: string;
  /** What the picture shows, printed on it under the title. */
  says: string;
  selection: string;
  panel: Panel;
  pickerOpen?: boolean;
  spacesOpen?: boolean;
  drawerOpen?: boolean;
  /** The standalone applet is open in the workspace. */
  applet?: boolean;
  pinned?: boolean;
  boardSettingsOpen?: boolean;
  linksAllowed?: boolean;
  /** The capture opens the linking card; the page only says so. */
  cardOpen?: boolean;
  helperOpen?: boolean;
  appearance?: boolean;
  /** The workspace states the OpenUI intent instead of the Board. */
  intent?: boolean;
};

const DESKTOP: Record<string, Shot> = {
  baseline: {
    point: 5,
    state: "baseline",
    says: "Current Header, tabs, Spaces control, sidebar rail, Board and status bar, unchanged; only the project picker row is added",
    selection: NESTED_SELECTION,
    panel: "terminals",
  },
  "picker-open": {
    point: 1,
    state: "picker-open",
    says: "Project picker OPEN: Hylla and Hylla mobile expanded (arrow), bage and Children’s book folded; the lit row is the selection",
    selection: NESTED_SELECTION,
    panel: "explorer",
    pickerOpen: true,
  },
  "picker-closed": {
    point: 1,
    state: "picker-closed",
    says: "Picker closed: the selected path Hylla › Hylla mobile › work/drawer stays shown at the top of the sidebar",
    selection: NESTED_SELECTION,
    panel: "explorer",
  },
  files: {
    point: 2,
    state: "files",
    says: "The selected project’s Files, in the current sidebar; the rail holds the project’s Files, Source Control, Terminals and Applets",
    selection: NESTED_SELECTION,
    panel: "explorer",
  },
  "source-control": {
    point: 2,
    state: "source-control",
    says: "The selected project’s Source Control, on its selected branch work/drawer",
    selection: NESTED_SELECTION,
    panel: "source-control",
  },
  spaces: {
    point: 2,
    state: "spaces-open",
    says: "Spaces list OPEN, as today: expandable collections, terminals with path lines, files, the lit space, New space; these are Hylla mobile’s",
    selection: NESTED_SELECTION,
    panel: "terminals",
    spacesOpen: true,
  },
  "before-pin": {
    point: 3,
    state: "before-pin",
    says: "Standalone applet open; Children’s book has no pins, and opening the applet put nothing in its Applets",
    selection: SIBLING_SELECTION,
    panel: "applets",
    applet: true,
  },
  "after-pin": {
    point: 3,
    state: "after-pin",
    says: "After an explicit Pin to this project: the applet is listed in Children’s book’s Applets; selection and source access unchanged",
    selection: SIBLING_SELECTION,
    panel: "applets",
    applet: true,
    pinned: true,
  },
  "board-setting": {
    point: 4,
    state: "link-setting-open",
    says: "Hylla mobile’s own Board, current look; its project settings OPEN with the setting for links to other projects’ cards",
    selection: NESTED_SELECTION,
    panel: "terminals",
    boardSettingsOpen: true,
    linksAllowed: true,
  },
  "cross-link": {
    point: 4,
    state: "cross-project-link",
    says: "Card OPEN on Hylla mobile’s board. Links row: one explicit link to the card “Spaces menu copy” on the Hylla project’s board",
    selection: NESTED_SELECTION,
    panel: "terminals",
    linksAllowed: true,
    cardOpen: true,
  },
  "helper-closed": {
    point: 7,
    state: "helper-closed",
    says: "Helper closed: only its launcher, at the status bar’s right end",
    selection: NESTED_SELECTION,
    panel: "terminals",
  },
  "helper-open": {
    point: 7,
    state: "helper-open",
    says: "Current helper window OPEN at bottom right; the workspace stays. Seeded words: help, a settings request, an appearance change; no model or tool ran",
    selection: NESTED_SELECTION,
    panel: "terminals",
    helperOpen: true,
  },
  "appearance-applied": {
    point: 7,
    state: "appearance-applied",
    says: "Helper closed after the appearance change asked for in it: sidebar text 13 → 15 px, the rest unchanged. Drawn by the demo page: no OpenUI, no tool call",
    selection: NESTED_SELECTION,
    panel: "explorer",
    appearance: true,
  },
  "openui-intent": {
    point: 6,
    state: "openui-intent",
    says: "OpenUI intent, NOT BUILT: the default look stays today’s Hylla; the workspace states the intent only. This still proves no OpenUI integration",
    selection: NESTED_SELECTION,
    panel: "terminals",
    intent: true,
  },
};

const TOUCH: Record<string, Shot> = {
  "picker-open": {
    point: 1,
    state: "picker-open",
    says: "Drawer OPEN, project picker OPEN inside it: the same nested tree",
    selection: NESTED_SELECTION,
    panel: "explorer",
    drawerOpen: true,
    pickerOpen: true,
  },
  "picker-closed": {
    point: 1,
    state: "picker-closed",
    says: "Drawer OPEN, picker closed: the selected path at the drawer’s top",
    selection: NESTED_SELECTION,
    panel: "explorer",
    drawerOpen: true,
  },
  "drawer-shut": {
    point: 1,
    state: "drawer-shut",
    says: "Drawer shut: the current bottom bar, unchanged; Sidebar opens the drawer with the picker",
    selection: NESTED_SELECTION,
    panel: "explorer",
  },
};

export type Scene = {
  device: Device;
  orient: Orient;
  id: string;
  shot: Shot;
};

function oneOf<T extends string>(value: string | null, allowed: T[]): T {
  if (value && (allowed as string[]).includes(value)) return value as T;
  throw new Error(
    `DEMO: expected one of ${allowed.join(", ")}, got ${JSON.stringify(value)}`,
  );
}

export function readScene(search: string): Scene {
  const p = new URLSearchParams(search);
  const device = oneOf<Device>(p.get("device"), ["desktop", "iphone", "ipad"]);
  const orient = oneOf<Orient>(p.get("orient"), [
    "landscape",
    "portrait",
    "compact",
  ]);
  const table = device === "desktop" ? DESKTOP : TOUCH;
  const id = oneOf(p.get("shot"), Object.keys(table));
  return { device, orient, id, shot: table[id] };
}

const DEVICE_NAME: Record<Device, string> = {
  desktop: "Desktop",
  iphone: "iPhone",
  ipad: "iPad",
};

export function title(scene: Scene): string {
  const orient =
    scene.orient === "compact" ? "compact width (Split View)" : scene.orient;
  return `DEMO · P${scene.shot.point} · ${scene.shot.state} · ${DEVICE_NAME[scene.device]} · ${orient}`;
}
