import {
  createHyllaClient,
  type HyllaClient,
  type WorkbenchLayout,
} from "@/lib/hylla";
import { LEGACY_LAYOUT_KEYS } from "@/modules/sidebar/layout";
import type {
  SidebarGroupId,
  SidebarLayout,
  SidebarViewId,
} from "@/modules/sidebar/types";
import { toast } from "sonner";
import { DEFAULT_MAIN, type MainViews } from "./mainViews";

/**
 * The desktop layout lives in ONE settings.db row, `ui.workbench` (DL-390).
 * It is read once before the shell's first render and written whole, after a
 * short quiet period, whenever the user changes it.
 *
 * Every failure is loud: a failed read shows the default and says so, a
 * failed write says the layout was not saved.
 */

/** Coalesces drag changes; orderly exits await a separate flush. */
export const SAVE_QUIET_MS = 300;

type Boot = {
  /** The saved row, or null when none is saved (or it could not be read). */
  row: WorkbenchLayout | null;
  /** Why the row could not be read; saving is off for the session. */
  loadError: string | null;
  /** False on the phone, which has no desktop layout, and after a failed read. */
  persist: boolean;
  /** The pre-settings.db app left a layout in localStorage to import. */
  hadLegacy: boolean;
};

const NOT_BOOTED: Boot = {
  row: null,
  loadError: null,
  persist: false,
  hadLegacy: false,
};

let boot: Boot = NOT_BOOTED;
let client: HyllaClient | null = null;
type Chosen = Record<SidebarGroupId, SidebarViewId | null>;
// Frozen: `chosen` is mutated in place, so a slice holding this object itself
// would carry one session's choice into every later reset.
const NONE_CHOSEN: Readonly<Chosen> = Object.freeze({
  primary: null,
  secondary: null,
});

const slices: {
  sidebar: SidebarLayout | null;
  /** The view last chosen per sidebar, kept while that sidebar is folded. */
  chosen: Chosen;
  sizes: Record<string, number>;
  main: MainViews;
} = {
  sidebar: null,
  chosen: { ...NONE_CHOSEN },
  sizes: {},
  main: DEFAULT_MAIN,
};
let timer: ReturnType<typeof setTimeout> | null = null;
let chain: Promise<void> = Promise.resolve();

function onPageHide(): void {
  // A leaving WebView cannot await IPC. Orderly exits await flushWorkbench.
  void flushWorkbench().catch(() => {
    // The write reports its failure.
  });
}

function hasLegacy(): boolean {
  try {
    return LEGACY_LAYOUT_KEYS.some(
      (key) => window.localStorage.getItem(key) !== null,
    );
  } catch {
    return false;
  }
}

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/**
 * Reads the row. Awaited before the shell renders, so the first paint is the
 * user's layout rather than the default snapping to it.
 */
export async function initWorkbench(opts: {
  persist: boolean;
  client?: HyllaClient;
}): Promise<void> {
  // A write the last session scheduled would land this one's slices in the
  // row without anything here having changed.
  if (timer !== null) {
    clearTimeout(timer);
    timer = null;
  }
  window.removeEventListener("pagehide", onPageHide);
  slices.sidebar = null;
  slices.chosen = { ...NONE_CHOSEN };
  slices.sizes = {};
  slices.main = DEFAULT_MAIN;
  if (!opts.persist) {
    boot = { ...NOT_BOOTED, hadLegacy: hasLegacy() };
    client = null;
    return;
  }
  client = opts.client ?? createHyllaClient();
  try {
    const row = await client.uiLayoutGet();
    // The row is written whole, so a size no component has seeded yet (a
    // panel not opened this session) must survive the next write.
    slices.sizes = row === null ? {} : { ...row.sizes };
    if (row !== null) slices.chosen = { ...row.chosen };
    boot = {
      row,
      loadError: null,
      persist: true,
      hadLegacy: row === null && hasLegacy(),
    };
    window.addEventListener("pagehide", onPageHide);
  } catch (e) {
    boot = {
      row: null,
      loadError: message(e),
      persist: false,
      hadLegacy: false,
    };
  }
}

export function workbenchBoot(): Readonly<Boot> {
  return boot;
}

/** Says, once, that the saved layout could not be read. */
export function reportLoadError(): void {
  if (boot.loadError === null) return;
  toast.error("Layout not loaded. Using the default.", {
    description: `Changes are not saved this session. ${boot.loadError}`,
  });
}

/** A sidebar's choice while it still holds that view; a view moved away is no choice. */
function heldChoice(
  sidebar: SidebarLayout,
  group: SidebarGroupId,
): SidebarViewId | null {
  const view = slices.chosen[group];
  return view !== null && sidebar.groups[group].includes(view) ? view : null;
}

/** The row as the current slices describe it; null until the sidebars report. */
export function workbenchDocument(): WorkbenchLayout | null {
  const sidebar = slices.sidebar;
  if (sidebar === null) return null;
  return {
    version: 1,
    primarySide: sidebar.primarySide,
    regions: {
      primary: [...sidebar.groups.primary],
      secondary: [...sidebar.groups.secondary],
      main: [...slices.main.order],
    },
    active: { ...sidebar.active },
    chosen: {
      primary: heldChoice(sidebar, "primary"),
      secondary: heldChoice(sidebar, "secondary"),
    },
    minimized: [...slices.main.minimized],
    sizes: { ...slices.sizes },
  };
}

type FlushOptions = {
  /** The awaiting exit surface reports this write's rejection inline. */
  reportError?: "caller" | "toast";
};

function write({ reportError = "toast" }: FlushOptions = {}): Promise<void> {
  const doc = workbenchDocument();
  const to = client;
  if (!boot.persist || doc === null || to === null) return chain;
  chain = chain.then(() =>
    to.uiLayoutSet(doc).catch((e: unknown) => {
      if (reportError === "toast") {
        toast.error("Layout not saved", { description: message(e) });
      }
      throw e;
    }),
  );
  // The next write must not inherit this one's failure.
  const done = chain;
  chain = chain.catch(() => {});
  return done;
}

function schedule(): void {
  if (!boot.persist) return;
  if (timer !== null) clearTimeout(timer);
  timer = setTimeout(() => {
    timer = null;
    void write().catch(() => {
      // Already reported by `write`.
    });
  }, SAVE_QUIET_MS);
}

/** Writes now; caller-owned errors still reject, without a duplicate toast. */
export function flushWorkbench(options: FlushOptions = {}): Promise<void> {
  if (timer !== null) {
    clearTimeout(timer);
    timer = null;
  }
  return write(options);
}

/** Records a slice's starting value without writing it. */
export function seedSidebar(layout: SidebarLayout): void {
  slices.sidebar = layout;
}
export function seedSize(group: SidebarGroupId, px: number): void {
  slices.sizes[group] = px;
}
export function seedMain(main: MainViews): void {
  slices.main = main;
}

/**
 * A panel's or box's size the user chose, by name, px; `undefined` when none
 * is known. Kept in memory where nothing persists (the phone, a standalone
 * route), so it lasts the session there.
 */
export function uiSize(key: string): number | undefined {
  const px = slices.sizes[key];
  return typeof px === "number" && Number.isFinite(px) ? px : undefined;
}

/** Records a size the user chose; written with the rest of the row. */
export function saveUiSize(key: string, px: number): void {
  slices.sizes[key] = Math.round(px);
  schedule();
}

/** The view last chosen in `group`, or null when none is known. */
export function chosenView(group: SidebarGroupId): SidebarViewId | null {
  return slices.chosen[group];
}
/** Records a starting choice for a sidebar the row knew nothing of, without writing. */
export function seedChosen(group: SidebarGroupId, view: SidebarViewId): void {
  if (slices.chosen[group] === null) slices.chosen[group] = view;
}
/** The person chose `view` in `group`; written with the rest of the row. */
export function chooseView(group: SidebarGroupId, view: SidebarViewId): void {
  slices.chosen[group] = view;
  schedule();
}

export function saveSidebar(layout: SidebarLayout): void {
  slices.sidebar = layout;
  schedule();
}
export function saveSize(group: SidebarGroupId, px: number): void {
  slices.sizes[group] = Math.round(px);
  schedule();
}
export function saveMain(main: MainViews): void {
  slices.main = main;
  schedule();
}

/**
 * Copies the layout the pre-settings.db app kept in localStorage into the row,
 * once, and removes the old keys only after the row is saved.
 */
export async function importLegacyLayout(): Promise<void> {
  if (!boot.persist || !boot.hadLegacy) return;
  try {
    await flushWorkbench();
  } catch {
    // Reported by `write`; the old keys stay so the next launch retries.
    return;
  }
  boot = { ...boot, hadLegacy: false };
  for (const key of LEGACY_LAYOUT_KEYS) {
    try {
      window.localStorage.removeItem(key);
    } catch {
      // A key that cannot be removed is re-imported next launch, harmlessly:
      // a saved row always wins over it.
    }
  }
}
