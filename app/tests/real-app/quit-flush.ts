import {
  existsSync,
  mkdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { CLI, DATA, WEBDRIVER } from "./links-relaunch";
import type { WebDriver } from "./webdriver";

/**
 * WHAT THE PAGE KEPT JUST BEFORE A QUIT IS THERE AFTER A RELAUNCH, AND WHAT
 * IT COULD NOT KEEP IS LOGGED AS IT QUITS ANYWAY, WITH NOTHING ASKED, on the
 * real desktop app. Two specs on one data dir, home and bundle id
 * (`quit_flush` in `src-tauri/tests/it/real_app_board_specs.rs`):
 *
 *   quit-flush-before.test.ts  writes, then quits
 *                              `HYLLA_REALAPP_QUIT_FLUSH_WAIT_MS` after the
 *                              last write
 *   quit-flush-after.test.ts   on the app launched again: what was written
 *                              is there
 *
 * `HYLLA_REALAPP_QUIT_FLUSH_MODE` says what is written:
 *
 *   storage   one localStorage key, nothing else, then `app_quit`, the exit
 *             the page's own quit takes
 *   burst     many localStorage writes in a row, the last just before
 *             `app_quit`
 *   board     words typed into a comment box, whose board copy follows the
 *             typing only once it rests, then the menu's Quit as a person
 *             chooses it; read back from the board before the box opens, so
 *             the relaunched box's own save cannot hide a loss
 *   device    words typed into a comment box, each write to this device's
 *             recovery store held at the page's IPC for `DEVICE_HOLD_MS`,
 *             then the menu's Quit in the same script as the last words: the
 *             app ends only once the store has the last words, so a quit that
 *             did not wait for the store loses them. Read from the store
 *             before the box opens, then seen in the reopened box
 *
 * and, as `board` but with the board unable to take the last words, so the
 * quit must log what it did not save and quit anyway. The test holds the
 * page's `app_quit` at its IPC (`holdQuit`) to read the log on a page still
 * open, then lets it go:
 *
 *   offline   every draft save the page sends fails, as a board it cannot
 *             reach does
 *   lost      the save reaches the board, which takes it, and its answer
 *             never comes back to the page
 *   newer     another device saved newer words first: they must stay
 *   readonly  the data folder moves away while the app runs: recovery and
 *             layout writes fail, but open board handles may still write.
 *             With the quit held and the folder back, both draft copies must
 *             drain before the quit is let go.
 */

export const PHASE = process.env.HYLLA_REALAPP_QUIT_FLUSH;
export const FILE = process.env.HYLLA_REALAPP_QUIT_FLUSH_FILE;
export const MODE = process.env.HYLLA_REALAPP_QUIT_FLUSH_MODE;
export const WAIT_MS = Number(
  process.env.HYLLA_REALAPP_QUIT_FLUSH_WAIT_MS ?? "0",
);
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;

/** The modes whose last words the board cannot take before the quit. */
export const REFUSED = ["offline", "lost", "newer", "readonly"] as const;
export type Refused = (typeof REFUSED)[number];
/**
 * Modes that type into draft boxes while the board cannot take their words,
 * so only this device's own copy can hold them:
 *
 *   drafts-burst  then 400 keys of the page's own written at once, and
 *                 `app_quit` at once
 *   drafts-quiet  the same with no burst: its control
 *   drafts-kill   then the harness kills the app (SIGKILL), once each box
 *                 says its words are kept, where the page says so
 *   drafts-last   then, in one script, the busy keys written three times
 *                 over, the open box's last words typed, and `app_quit`: the
 *                 shape of the raw burst that lost keys, with a box's own
 *                 write the last before the quit
 *   drafts-last-1, drafts-last-0
 *                 the same with the busy keys written once, or not at all
 *   drafts-last-kill
 *                 the same as drafts-last, but the script does not quit: the
 *                 harness kills the app (SIGKILL) at once after it
 */
export const DRAFT_MODES = [
  "drafts-burst",
  "drafts-quiet",
  "drafts-kill",
  "drafts-last",
  "drafts-last-1",
  "drafts-last-0",
  "drafts-last-kill",
] as const;
export type DraftMode = (typeof DRAFT_MODES)[number];
const MODES = [
  "storage",
  "burst",
  "board",
  "device",
  ...REFUSED,
  ...DRAFT_MODES,
];

/**
 * How long `device` holds each recovery-store write: long enough that a quit
 * which did not wait for it ends the app first, and well inside the quit's
 * own bound (`SAVE_WITHIN_MS`, 5 s), so a quit that waits is not cut short.
 */
export const DEVICE_HOLD_MS = 1500;

export function declaredFor(phase: "before" | "after"): boolean {
  return (
    WEBDRIVER !== undefined &&
    DATA !== undefined &&
    CLI !== undefined &&
    FILE !== undefined &&
    MODES.includes(MODE ?? "") &&
    PHASE === phase
  );
}

/** What the first phase wrote, for the second to find. */
export type Made =
  | { mode: "storage"; key: string; value: string; quitAt: number }
  | { mode: "burst"; prefix: string; count: number; quitAt: number }
  | {
      mode: "device";
      host: string;
      /** What the store held, as proven, before the last words. */
      middle: string;
      last: string;
      quitAt: number;
    }
  | {
      mode: DraftMode;
      /** Independent durable Markdown, projected words and keyed link identity. */
      boxes: {
        host: string;
        storedText: string;
        shownText: string;
        link: {
          key: string;
          title: string;
          target: { kind: "card"; id: string };
        };
      }[];
      /** Whether the page said each box was kept before the app ended. */
      waitedForKept: boolean;
      /** When the last box was done, in ms since the epoch. */
      typedAt: number;
      /** The page's own busy keys, when the mode wrote them. */
      busy?: { prefix: string; count: number; rounds: number };
    }
  | {
      mode: "board" | Refused;
      host: string;
      first: string;
      last: string;
      /** What another device saved, for `newer`. */
      other?: string;
      /** What the quit logged as not saved. */
      said?: string;
      /** A held quit followed by a proven save after the directory returned. */
      restoredDrain?: boolean;
      quitAt: number;
    };

/** Where the app writes AppKit's report on the quit's native input. */
const NATIVE_REPORT = path.join(
  tmpdir(),
  `hylla-quit-flush-native-${process.pid}.json`,
);
/**
 * Script text choosing the menu's Quit through AppKit, as a person does and
 * as `WebDriver.nativeInput` asks for it, so a page script can quit in the
 * same turn as an edit. AppKit's report goes to `NATIVE_REPORT`.
 */
export const MENU_QUIT = `window.__TAURI_INTERNALS__.invoke("plugin:event|emit", {
  event: "wdio-native-input",
  payload: { input: { kind: "quit_menu_item" }, report: ${JSON.stringify(NATIVE_REPORT)} },
})`;

/** Clears an old report, so the next one read is this quit's. */
export function forgetMenuQuit(): void {
  rmSync(NATIVE_REPORT, { force: true });
}

/**
 * Waits for AppKit's report that the menu's Quit was chosen, and removes it.
 * Read from the file alone: the app may be gone by now.
 */
export async function menuQuitChosen(wait = 0): Promise<void> {
  const until = Date.now() + wait + 20_000;
  while (!existsSync(NATIVE_REPORT)) {
    if (Date.now() > until) {
      throw new Error("AppKit never reported the menu's Quit");
    }
    await new Promise((r) => setTimeout(r, 50));
  }
  const answer = JSON.parse(readFileSync(NATIVE_REPORT, "utf8"));
  rmSync(NATIVE_REPORT, { force: true });
  if (answer.error) throw new Error(`native input: ${answer.error}`);
}

/**
 * Runs `edit` in the page, if any, then quits `wait` ms later as a person
 * does, by the menu's Quit, in one script: nothing of the test's runs between
 * them. Nothing is asked: the page saves, and the app ends. The script's
 * answer may never come: the app may be gone.
 */
export async function quit(wd: WebDriver, wait = 0, edit = ""): Promise<void> {
  forgetMenuQuit();
  await wd
    .runAsync(
      `const done = arguments[arguments.length - 1];
       ${edit}
       setTimeout(() => ${MENU_QUIT}, arguments[0]);
       done(true);`,
      wait,
    )
    .catch(() => null);
  await menuQuitChosen(wait);
}

/**
 * Runs `edit` in the page, then saves `text` as `host`'s draft over `base`
 * as another of the person's devices does, straight to the desktop, then
 * quits by the menu's Quit: the box holds words typed here that the board has
 * not seen, over a version the other device already wrote on.
 */
export async function quitAfterAnotherDevice(
  wd: WebDriver,
  edit: string,
  host: string,
  text: string,
  base: string,
): Promise<void> {
  forgetMenuQuit();
  const out = await wd.runAsync<unknown>(
    `const done = arguments[arguments.length - 1];
     ${edit}
     window.__TAURI_INTERNALS__.invoke("hylla_draft_save", {
       request: { card_id: arguments[0], text: arguments[1], to: [], links: [], base: arguments[2] },
     }).then((out) => {
       ${MENU_QUIT};
       done(out);
     }, (e) => done({ error: String(e) }));`,
    host,
    text,
    base,
  );
  if ((out as { outcome?: string }).outcome !== "saved") {
    throw new Error(`another device's save: ${JSON.stringify(out)}`);
  }
  await menuQuitChosen();
}

/**
 * Holds the page's `app_quit` at its own IPC and keeps every line the page
 * logs as an error, in `window.__quitFlushQuit`: the page has saved what it
 * could and told the app to quit, and it is still open to be read.
 * `letQuitGo` sends the held `app_quit` on.
 */
export async function holdQuit(wd: WebDriver): Promise<void> {
  const ok = await wd.runAsync<boolean>(
    `const done = arguments[arguments.length - 1];
     const internals = window.__TAURI_INTERNALS__;
     const original = window.fetch.bind(window);
     const quit = internals.convertFileSrc("app_quit", "ipc");
     const held = { logged: [], asked: false, release: () => {} };
     window.__quitFlushQuit = held;
     const error = console.error.bind(console);
     console.error = (...args) => {
       held.logged.push(args.map(String).join(" "));
       error(...args);
     };
     window.fetch = (input, options) => {
       if (input !== quit) return original(input, options);
       held.asked = true;
       return new Promise((resolve) => {
         held.release = () => resolve(original(input, options));
       });
     };
     done(true);`,
  );
  if (ok !== true) throw new Error("the quit hold was not installed");
}

/** What `notSavedLogged` returns when the quit logged nothing as not saved. */
const NOTHING_LOGGED = "(the quit logged nothing as not saved)";

/**
 * Waits for the page to tell the app to quit (`holdQuit` holds it there),
 * and returns the line it logged for what it did not save. A question on
 * screen by then is said as one: a quit asks nothing.
 */
export async function notSavedLogged(wd: WebDriver): Promise<string> {
  return wd.until(
    "the quit's log of what it did not save",
    () =>
      wd.run<string | null>(
        `const held = window.__quitFlushQuit;
         if (!held.asked) return null;
         if (document.querySelector('[role="alertdialog"]')) return "(the quit asked a question)";
         return held.logged.find((line) => line.startsWith("quit: not saved:")) ?? arguments[0];`,
        NOTHING_LOGGED,
      ),
    // The quit's own bound is 5 s; the rest is the page's.
    20_000,
  );
}

/** Sends the held `app_quit` on. The answer may never come: the app may be gone. */
export async function letQuitGo(wd: WebDriver): Promise<void> {
  await wd
    .runAsync(
      `const done = arguments[arguments.length - 1];
       setTimeout(() => window.__quitFlushQuit.release(), 0);
       done(true);`,
    )
    .catch(() => null);
}

/**
 * Makes the page's draft saves fail as `mode` says, at the page's own IPC:
 * `offline` answers each with an error before it reaches the desktop;
 * `lost` lets it reach the desktop, which saves it, and never answers.
 * Every other command goes through as it is.
 */
export async function breakDraftSaves(
  wd: WebDriver,
  mode: "offline" | "lost",
): Promise<void> {
  const ok = await wd.runAsync<boolean>(
    `const done = arguments[arguments.length - 1];
     const mode = arguments[0];
     const internals = window.__TAURI_INTERNALS__;
     const original = window.fetch.bind(window);
     const save = internals.convertFileSrc("hylla_draft_save", "ipc");
     window.__quitFlushFault = { saves: 0 };
     window.fetch = (input, options) => {
       if (input !== save) return original(input, options);
       window.__quitFlushFault.saves++;
       if (mode === "offline") {
         return Promise.resolve(new Response(JSON.stringify("the board cannot be reached (test fault)"), {
           headers: { "Content-Type": "application/json", "Tauri-Response": "error" },
         }));
       }
       original(input, options);
       return new Promise(() => {});
     };
     done(true);`,
    mode,
  );
  if (ok !== true) throw new Error("the draft-save fault was not installed");
}

/**
 * Holds every recovery-store write the page sends for `ms` at the page's own
 * IPC, then sends it on as it was; `window.__quitFlushHold.held` counts them.
 * Every other command goes through at once.
 */
export async function holdRecoveryWrites(
  wd: WebDriver,
  ms: number,
): Promise<void> {
  const ok = await wd.runAsync<boolean>(
    `const done = arguments[arguments.length - 1];
     const ms = arguments[0];
     const internals = window.__TAURI_INTERNALS__;
     const original = window.fetch.bind(window);
     const write = internals.convertFileSrc("hylla_recovery_write", "ipc");
     window.__quitFlushHold = { held: 0 };
     window.fetch = (input, options) => {
       if (input !== write) return original(input, options);
       window.__quitFlushHold.held++;
       return new Promise((r) => setTimeout(r, ms)).then(() => original(input, options));
     };
     done(true);`,
    ms,
  );
  if (ok !== true) throw new Error("the recovery-write hold was not installed");
}

/**
 * Script text appending `more` to the comment box as typing does, through
 * the setter React reads, so the box's own change handler runs.
 */
export function appendToBox(box: string, more: string): string {
  return `{
    const b = document.querySelector(${JSON.stringify(box)});
    const set = Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value").set;
    set.call(b, b.value + ${JSON.stringify(more)});
    b.dispatchEvent(new Event("input", { bubbles: true }));
  }`;
}

/** The board's copy of `host`'s comment draft, or `null`. */
export async function boardDraft(
  wd: WebDriver,
  host: string,
): Promise<{ text: string; at: string; version: string } | null> {
  const read = await wd.invoke("hylla_draft_get", {
    request: { card_id: host },
  });
  if (!("ok" in read)) throw new Error(`draft_get: ${JSON.stringify(read)}`);
  return read.ok as { text: string; at: string; version: string } | null;
}

/** Read durable recovery bytes before a mounted box can save over a loss. */
export async function deviceDraft(
  wd: WebDriver,
  host: string,
): Promise<string> {
  return (await deviceDraftBody(wd, host)).text;
}

export async function deviceDraftBody(
  wd: WebDriver,
  host: string,
): Promise<{ text: string; links?: unknown }> {
  const key = `comment/${encodeURIComponent(host)}`;
  const read = await wd.invoke("hylla_recovery_load");
  if (!("ok" in read)) {
    throw new Error(`recovery_load ${key}: ${JSON.stringify(read)}`);
  }
  const loaded = read.ok as {
    records?: { key: string; body?: { text?: unknown; links?: unknown } }[];
    unreadable?: { key: string | null; why: string }[];
  } | null;
  if (
    !loaded ||
    !Array.isArray(loaded.records) ||
    !Array.isArray(loaded.unreadable)
  ) {
    throw new Error(
      `malformed recovery_load ${key}: ${JSON.stringify(read.ok)}`,
    );
  }
  if (loaded.unreadable.length > 0) {
    throw new Error(
      `unreadable recovery_load ${key}: ${JSON.stringify(loaded.unreadable)}`,
    );
  }
  if (
    loaded.records.some((record) => !record || typeof record.key !== "string")
  ) {
    throw new Error(
      `malformed recovery records ${key}: ${JSON.stringify(loaded.records)}`,
    );
  }
  const records = loaded.records.filter((record) => record.key === key);
  if (records.length !== 1) {
    throw new Error(
      `missing or duplicate recovery record ${key}: found ${records.length}`,
    );
  }
  const text = records[0].body?.text;
  if (typeof text !== "string") {
    throw new Error(
      `malformed recovery text ${key}: ${JSON.stringify(records[0])}`,
    );
  }
  return { text, links: records[0].body?.links };
}

/** A screenshot of the app, for a person to read, when shots are asked for. */
export async function quitShot(wd: WebDriver, name: string): Promise<void> {
  if (!SHOTS) return;
  mkdirSync(SHOTS, { recursive: true });
  writeFileSync(
    path.join(SHOTS, `quit-flush-${MODE}-${PHASE}-${name}.png`),
    await wd.screenshot(),
  );
}
