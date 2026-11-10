import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  fireEvent,
  isInaccessible,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import type { Root } from "react-dom/client";
import { expect, vi } from "vitest";
import { BOARDS, pathTo, TREE, type TreeNode } from "./fixture";

/**
 * Boots the demo through its real entry, `main.tsx`, with its real `ipc.ts`.
 * Each boot drops every app module, as a frame unloading does, so state that
 * lives only in a module's memory is gone and only what reached storage can
 * come back. The app's stores, Hylla's client and all the panels run as they
 * ship; jsdom's missing browser pieces are the only stand-ins.
 */

vi.setConfig({ testTimeout: 180_000 });

/** A board change arrives at the next mark poll, so reads wait past that. */
export const LONG = { timeout: 15_000 };

export const FULL = "?device=desktop&orient=landscape&shot=";

export const PROJECT_IDS = ["hylla", "hylla-mobile", "bage", "book"];
export const BRANCH_IDS = [
  "hylla@main",
  "hylla@work/navigation",
  "hylla-mobile@main",
  "hylla-mobile@work/drawer",
  "bage@main",
  "book@main",
];

export type Project = Extract<TreeNode, { kind: "project" }>;

export function allProjects(nodes: TreeNode[] = TREE): Project[] {
  return nodes.flatMap((n) =>
    n.kind === "project" ? [n, ...allProjects(n.children)] : [],
  );
}

export function allBranches(): string[] {
  return allProjects().flatMap((p) =>
    p.children.flatMap((c) => (c.kind === "branch" ? [c.id] : [])),
  );
}

export const escapeRe = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/* ------------------------------------------------------- browser stand-ins */

/** Lives across boots within one test, as a page's storage outlives a frame. */
export function stubStorage(): Storage & { keys: () => string[] } {
  const m = new Map<string, string>();
  const store = {
    get length() {
      return m.size;
    },
    clear: () => m.clear(),
    getItem: (k: string) => m.get(k) ?? null,
    key: (i: number) => [...m.keys()][i] ?? null,
    removeItem: (k: string) => void m.delete(k),
    setItem: (k: string, v: string) => void m.set(k, String(v)),
    keys: () => [...m.keys()],
  };
  vi.stubGlobal("localStorage", store);
  return store;
}

/** What the page reads as the system's colour scheme. */
export function stubSystemScheme(dark: boolean): void {
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: dark && query.includes("dark"),
    media: query,
    onchange: null,
    addEventListener: () => {},
    removeEventListener: () => {},
    addListener: () => {},
    removeListener: () => {},
    dispatchEvent: () => false,
  }));
}

/** What jsdom leaves out and the app reads; call from `beforeEach`. */
export function stubPage(): ReturnType<typeof stubStorage> {
  (
    globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
  ).IS_REACT_ACT_ENVIRONMENT = false;
  vi.stubEnv("VITE_HYLLA_AI_CHAT", "on");
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  stubSystemScheme(false);
  Element.prototype.scrollIntoView ??= () => {};
  Element.prototype.scrollTo ??= () => {};
  Element.prototype.setPointerCapture ??= () => {};
  Element.prototype.releasePointerCapture ??= () => {};
  Element.prototype.hasPointerCapture ??= () => false;
  return stubStorage();
}

/** jsdom lays nothing out, so the real virtualizer would mount no rows. */
export const allRows = {
  defaultRangeExtractor: () => [],
  useVirtualizer: ({ count }: { count: number }) => ({
    getTotalSize: () => count * 24,
    getVirtualItems: () =>
      Array.from({ length: count }, (_, index) => ({
        index,
        key: index,
        size: 24,
        start: index * 24,
      })),
    scrollToIndex: () => {},
    measure: () => {},
  }),
};

/* ------------------------------------------------------------- the entry */

// On the global: dropping every module also drops this file's own instance,
// while the mock that records a root keeps the instance it was made from.
function roots(): Root[] {
  const g = globalThis as { __demoRoots?: Root[] };
  g.__demoRoots ??= [];
  return g.__demoRoots;
}

/**
 * The real `createRoot`, recording what it makes, so a test can unmount what
 * the entry mounted. For `vi.mock("react-dom/client", …)`.
 */
export function recordRoots(real: typeof import("react-dom/client")) {
  const createRoot: typeof real.createRoot = (...args) => {
    const root = real.createRoot(...args);
    roots().push(root);
    return root;
  };
  const whole = (real as unknown as { default?: object }).default ?? real;
  return { ...real, createRoot, default: { ...whole, createRoot } };
}

export const settle = (ms = 20) =>
  act(async () => {
    await new Promise((done) => setTimeout(done, ms));
  });

/** The frame going away: everything mounted ends. Storage stays. */
export async function unload(): Promise<void> {
  for (const root of roots().splice(0)) act(() => root.unmount());
  // A panel's cleanup asks the desktop on its way out.
  await settle();
  clearMocks();
  document.body.innerHTML = "";
  document.body.removeAttribute("style");
  document.documentElement.className = "";
  document.documentElement.removeAttribute("style");
}

/** The frame loading the page at `query`. Rejects with what the entry threw. */
export async function boot(query = ""): Promise<void> {
  await unload();
  vi.resetModules();
  document.body.innerHTML = `<div id="openui-demo-root"></div>`;
  window.history.replaceState(null, "", `/openui-demo.html${query}`);
  await import("./main");
  await waitFor(
    () => expect(document.querySelector("[data-demo-ready]")).not.toBeNull(),
    LONG,
  );
}

export async function endTest(): Promise<void> {
  await unload();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
}

/* ------------------------------------------------------------- what is read */

export const firstLine = () =>
  document.querySelector("[data-demo-label] p")?.textContent ?? "";

/** The label's own words, without the names of any control it holds. */
export function labelWords(): string {
  const label = document.querySelector("[data-demo-label]");
  if (!label) throw new Error("no demo label on the page");
  const copy = label.cloneNode(true) as Element;
  for (const c of copy.querySelectorAll("button,[role=button],a")) c.remove();
  return copy.textContent ?? "";
}

export const alerts = () =>
  screen.queryAllByRole("alert").map((a) => a.textContent);

const UNSEEN =
  '.sr-only,.hidden,.invisible,[hidden],[aria-hidden="true"],[style*="display: none"],[style*="visibility: hidden"],details:not([open]) > :not(summary),script,style';

/** What a sighted person can read in `el`: jsdom paints nothing to ask. */
export function visibleText(el: Element): string {
  if (el.closest(UNSEEN) || isInaccessible(el)) return "";
  const copy = el.cloneNode(true) as Element;
  for (const gone of copy.querySelectorAll(UNSEEN)) gone.remove();
  return copy.textContent ?? "";
}

/**
 * A short stretch of the page saying all of `words`, read as a person reads
 * it. Bounded in size so words scattered over the page do not add up to one
 * statement.
 */
export function passage(words: RegExp[], limit = 400): string | null {
  for (const el of document.body.querySelectorAll("*")) {
    const raw = el.textContent ?? "";
    if (raw.length > limit || !words.every((w) => w.test(raw))) continue;
    const seen = visibleText(el);
    if (words.every((w) => w.test(seen))) return seen;
  }
  return null;
}

const NOT_HERE = /not in this demo/i;

export const noticeShowing = () =>
  [...document.querySelectorAll('[role="status"]')].some(
    (s) => NOT_HERE.test(s.textContent ?? "") && visibleText(s) !== "",
  );

/** The press raises the notice: one already up says nothing about the press. */
export async function expectNoticeFrom(el: Element): Promise<void> {
  await quiet();
  expect(noticeShowing(), "a notice was up before the press").toBe(false);
  press(el);
  await waitFor(() => expect(noticeShowing()).toBe(true), { timeout: 2000 });
}

export const demoKept = () =>
  Array.from({ length: localStorage.length }, (_, i) =>
    localStorage.key(i),
  ).filter((k) => k?.startsWith("hylla-demo-")).length > 0;

export const pickerLabel = () =>
  screen.getByTestId("project-picker").getAttribute("aria-label");

export const nameOfPath = (branchId: string) =>
  `Project: ${pathTo(branchId)
    .map((n) => n.name)
    .join(", ")}`;

/* ---------------------------------------------------------- what is done */

/** A person's click: Radix menus open on the press, others on the click. */
export function press(el: Element): void {
  fireEvent.pointerDown(el);
  fireEvent.mouseDown(el);
  fireEvent.pointerUp(el);
  fireEvent.mouseUp(el);
  fireEvent.click(el);
}

/**
 * A key on a focused control. jsdom has no key activation and no new test
 * dependency may supply one, so this does what a browser does: a native button
 * is clicked unless its handler took the key; anything else must handle the
 * key itself. A control that cannot take focus fails here. Tab order stays for
 * the real-app check.
 */
export function pressKey(el: HTMLElement, key: "Enter" | " "): void {
  el.focus();
  expect(document.activeElement).toBe(el);
  const allowed = fireEvent.keyDown(el, { key });
  fireEvent.keyUp(el, { key });
  if (allowed && el.tagName === "BUTTON") fireEvent.click(el);
}

export function closeOverlay(): void {
  fireEvent.keyDown(document.activeElement ?? document.body, {
    key: "Escape",
  });
}

export const rail = (label: string, dock = "Workspace") =>
  within(screen.getByRole("toolbar", { name: `${dock} panels` })).getByRole(
    "button",
    { name: label },
  );

/** The first visible control so named, wherever the demo's row puts it. */
export const demoControl = (name: RegExp) => {
  const [found] = screen.queryAllByRole("button", { name });
  if (!found) throw new Error(`no visible control named ${name}`);
  return found;
};

/** Selects a branch the way a person does: open, unfold, click its row. */
export async function pick(branchId: string): Promise<void> {
  const path = pathTo(branchId);
  const branch = path[path.length - 1];
  const owner = path[path.length - 2];
  if (!branch || !owner) throw new Error(`no such branch: ${branchId}`);
  press(screen.getByTestId("project-picker"));
  await screen.findByRole("region", { name: "Projects and branches" }, LONG);
  for (const step of path.slice(0, -1)) {
    const show = screen.queryByRole("button", {
      name: `Show what is in ${step.name}`,
    });
    if (show) press(show);
  }
  const toggle = screen.getByRole("button", {
    name: `Hide what is in ${owner.name}`,
  });
  const group = document.getElementById(
    toggle.getAttribute("aria-controls") ?? "",
  );
  // Direct rows only: a nested project's "main" is not this project's.
  const row = [...(group?.children ?? [])].find(
    (el) =>
      el.tagName === "BUTTON" &&
      el.textContent?.replace(/Selected$/, "") === branch.name,
  );
  if (!row) throw new Error(`no row for ${branchId} in the picker`);
  press(row);
  await waitFor(() => expect(pickerLabel()).toBe(nameOfPath(branchId)), LONG);
}

export async function openCard(title: string): Promise<HTMLElement> {
  fireEvent.click(
    await screen.findByRole(
      "button",
      { name: new RegExp(`^Open ${escapeRe(title)}`) },
      LONG,
    ),
  );
  return screen.findByRole("region", { name: title }, LONG);
}

const LINKS_SWITCH = { name: /links to other projects/i };

/** Sets the board's link setting through its own settings popover. */
export async function setLinks(project: string, on: boolean): Promise<void> {
  press(screen.getByRole("button", { name: `${project} board settings` }));
  const flip = await screen.findByRole("switch", LINKS_SWITCH, LONG);
  if ((flip.getAttribute("aria-checked") === "true") !== on) press(flip);
  await waitFor(() =>
    expect(flip.getAttribute("aria-checked")).toBe(String(on)),
  );
  closeOverlay();
  await waitFor(() =>
    expect(screen.queryByRole("switch", LINKS_SWITCH)).toBeNull(),
  );
}

/** Whether the board's link setting reads on, from its own settings popover. */
export async function linksOn(project: string): Promise<boolean> {
  press(
    await screen.findByRole(
      "button",
      { name: `${project} board settings` },
      LONG,
    ),
  );
  const flip = await screen.findByRole("switch", LINKS_SWITCH, LONG);
  const on = flip.getAttribute("aria-checked") === "true";
  closeOverlay();
  await waitFor(() =>
    expect(screen.queryByRole("switch", LINKS_SWITCH)).toBeNull(),
  );
  return on;
}

export type ThemeMode = "light" | "dark" | "system";

/** The mode the app's own settings read back: the row its `setMode` writes. */
export const themeMode = async (): Promise<ThemeMode> => {
  const { loadPreferences } = await import("@/modules/settings/store");
  return (await loadPreferences()).theme;
};

/** The colour the provider applied; nothing else writes this on the root. */
export const appliedBackground = () =>
  document.documentElement.style.getPropertyValue("--background");

/** A menu, radios or a cycling button: any of them is a switch. */
export async function chooseTheme(mode: ThemeMode): Promise<void> {
  const named = new RegExp(`\\b${mode}\\b`, "i");
  for (let tries = 0; tries < 4; tries += 1) {
    const was = await themeMode();
    if (was === mode) return;
    press(demoControl(/\btheme\b/i));
    await settle(50);
    const option = [
      ...screen.queryAllByRole("menuitemradio"),
      ...screen.queryAllByRole("menuitem"),
      ...screen.queryAllByRole("radio"),
    ].find((o) => named.test(nameOf(o)));
    if (option) press(option);
    for (let waited = 0; waited < 500; waited += 25) {
      if ((await themeMode()) !== was) break;
      await settle(25);
    }
  }
  expect(await themeMode(), `the theme switch never reached ${mode}`).toBe(
    mode,
  );
}

/** Brings Applets up, whichever panel was showing. */
export async function showApplets(): Promise<void> {
  press(rail("Applets"));
  await screen.findByRole("region", { name: "Applets" }, LONG);
}

// Found afresh each time: a selection may remount the panel, and a hold on the
// old node would read as an empty list.
export const appletsPanel = () =>
  screen.getByRole("region", { name: "Applets" });

export const pinButtons = () =>
  within(appletsPanel()).queryAllByRole("button", { name: /^pin\b/i });

export const unpinButtons = () =>
  within(appletsPanel()).queryAllByRole("button", { name: /^unpin\b/i });

export const nameOf = (el: Element) =>
  el.getAttribute("aria-label") ?? el.textContent ?? "";

/** The quiz's control among `found`; every test pins that one applet. */
export function quizIn(found: HTMLElement[], applet: string): HTMLElement {
  const hit = found.find((b) => nameOf(b).includes(applet));
  if (!hit) throw new Error(`no control for ${applet} in the picker`);
  return hit;
}

/* ------------------------------------------------------- the silence sweep */

const CONTROL =
  'button,a[href],[role="button"],[role="tab"],[role="switch"],[role="checkbox"],[role="menuitem"]';

// Pressing what is already on changes nothing, and rightly so.
const ALREADY_ON =
  ":disabled,[aria-disabled='true'],[aria-pressed='true'],[aria-selected='true'],[aria-current]";

// Refresh re-reads a fixture that cannot differ, so its effect has no trace on
// screen. Reset demo and the theme switch have their own tests: going from
// system to light can leave the page as it was, and rightly. The last three are
// menus a pointer press opens in a real browser and not here, for a cause not
// found; the real-frame check presses them instead.
const NOT_SWEPT =
  /^refresh\b|reset demo|\btheme\b|^new tab$|^select language for |^(main|work\/\S+)$/i;

const QUIET_MS = 200;

const pageBytes = () =>
  document.documentElement.className + document.body.innerHTML;

/**
 * Waits until nothing on the page has moved for a while, so what lands from an
 * earlier cause is never credited to the next press. A page that never rests
 * would make every reading meaningless, so it throws.
 */
export async function quiet(limit = 10_000): Promise<void> {
  const began = Date.now();
  let last = pageBytes();
  let still = Date.now();
  while (Date.now() - still < QUIET_MS) {
    if (Date.now() - began > limit) {
      throw new Error(`the page did not go quiet within ${limit} ms`);
    }
    await settle(25);
    const now = pageBytes();
    if (now !== last) {
      last = now;
      still = Date.now();
    }
  }
}

const CARD_TITLES = Object.values(BOARDS).flatMap((b) =>
  b.free_cards.map((c) => c.title),
);

const aCardShows = () =>
  [...document.querySelectorAll('[aria-label^="Open "]')].some((el) =>
    CARD_TITLES.some((title) =>
      el.getAttribute("aria-label")?.startsWith(`Open ${title}`),
    ),
  );

/** The board has its first card and the page has stopped moving. */
export async function settledBoard(): Promise<void> {
  await waitFor(
    () => expect(aCardShows(), "the board drew no card").toBe(true),
    LONG,
  );
  await quiet();
}

const PRESSED = "data-sweep-pressed";

// How a thing looks and how it is wired, not what the page holds: a highlight
// moving to the pressed row, or from the last one, changes nothing a person
// asked for.
const LOOK =
  /^(class|style|id|for|tabindex|data-.*|aria-(selected|current|activedescendant|controls|labelledby|describedby|owns))$/;

/**
 * What the page holds, without the pressed control's own look and without what
 * only a screen reader is told.
 */
function pageHolds(): string {
  const copy = document.body.cloneNode(true) as HTMLElement;
  for (const el of copy.querySelectorAll(`[${PRESSED}],.sr-only`)) el.remove();
  for (const el of [copy, ...copy.querySelectorAll("*")]) {
    for (const attr of [...el.attributes]) {
      if (LOOK.test(attr.name)) el.removeAttribute(attr.name);
    }
  }
  const dark = document.documentElement.classList.contains("dark");
  return `${dark ? "dark" : "light"}\n${copy.innerHTML}`;
}

const alertCount = () => document.querySelectorAll('[role="alert"]').length;

async function pressAndRead(
  el: Element,
): Promise<{ acted: boolean; alerted: boolean }> {
  await quiet();
  const noticeBefore = noticeShowing();
  const alertsBefore = alertCount();
  el.setAttribute(PRESSED, "");
  const before = pageHolds();
  press(el);
  let raised = false;
  for (let waited = 0; waited < 400 && !raised; waited += 25) {
    await settle(25);
    raised = !noticeBefore && noticeShowing();
  }
  // Read at rest: a busy spinner that comes and goes leaves nothing done.
  await quiet();
  return {
    acted: raised || pageHolds() !== before,
    alerted: alertCount() > alertsBefore,
  };
}

/**
 * Whether a press raised the notice or changed something on the page other than
 * the pressed control's own look.
 */
export const acts = async (el: Element) => (await pressAndRead(el)).acted;

function controlsIn(scope: Element): Map<string, Element> {
  const found = new Map<string, Element>();
  const seen = new Map<string, number>();
  for (const el of scope.querySelectorAll(CONTROL)) {
    if (el.matches(ALREADY_ON) || isInaccessible(el)) continue;
    const name = (
      el.getAttribute("aria-label") ??
      el.getAttribute("title") ??
      el.textContent ??
      ""
    ).trim();
    if (NOT_SWEPT.test(name)) continue;
    const nth = seen.get(name) ?? 0;
    seen.set(name, nth + 1);
    found.set(nth === 0 ? name : `${name} #${nth + 1}`, el);
  }
  return found;
}

export type Sweep = {
  /** The controls found on the first look. Zero proves nothing. */
  visited: number;
  /** Pressed: nothing but its own look changed, and no notice was raised. */
  silent: string[];
  /** Pressed: a new alert, which stays on the page for good. */
  alerted: string[];
  /** Named on the first look and gone after a fresh boot. */
  unreachable: string[];
};

/**
 * Presses every live control in a scope. Each press gets a fresh page with
 * nothing saved, so no press is read against what an earlier one left. Boards
 * only: the first card is how it knows the page has loaded.
 */
export async function sweep(
  query: string,
  scope: () => Element | null = () => document.body,
  open: () => Promise<void> = async () => {},
): Promise<Sweep> {
  const fresh = async (): Promise<Element | null> => {
    localStorage.clear();
    await boot(query);
    await settledBoard();
    if (scope() === null) {
      await open();
      await quiet();
    }
    return scope();
  };
  const first = await fresh();
  const names = first ? [...controlsIn(first).keys()] : [];
  const out: Sweep = {
    visited: names.length,
    silent: [],
    alerted: [],
    unreachable: [],
  };
  for (const name of names) {
    const here = await fresh();
    const target = here ? controlsIn(here).get(name) : undefined;
    if (!target) {
      out.unreachable.push(name);
      continue;
    }
    const { acted, alerted } = await pressAndRead(target);
    if (!acted) out.silent.push(name);
    if (alerted) out.alerted.push(name);
  }
  return out;
}
