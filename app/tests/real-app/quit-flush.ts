import { tmpdir } from "node:os";
import path from "node:path";
import { CLI, DATA, WEBDRIVER } from "./links-relaunch";
import type { WebDriver } from "./webdriver";

/**
 * WHAT THE PAGE KEPT JUST BEFORE AN ANSWERED QUIT IS THERE AFTER A RELAUNCH,
 * on the real desktop app. Two specs on one data dir, home and bundle id
 * (`quit_flush` in `src-tauri/tests/real_app_board_specs.rs`):
 *
 *   quit-flush-before.test.ts  writes, then quits
 *                              `HYLLA_REALAPP_QUIT_FLUSH_WAIT_MS` after the
 *                              last write
 *   quit-flush-after.test.ts   on the app launched again: what was written
 *                              is there
 *
 * `HYLLA_REALAPP_QUIT_FLUSH_MODE` says what is written:
 *
 *   storage  one localStorage key, nothing else, then `app_quit`, the exit
 *            the page's answered Quit takes
 *   board    words typed into a comment box, whose board copy follows the
 *            typing only once it rests, then a quit answered in
 *            "Quit Hylla?" as a person answers it; read back from the board
 *            before the box opens, so the relaunched box's own save cannot
 *            hide a loss
 */

export const PHASE = process.env.HYLLA_REALAPP_QUIT_FLUSH;
export const FILE = process.env.HYLLA_REALAPP_QUIT_FLUSH_FILE;
export const MODE = process.env.HYLLA_REALAPP_QUIT_FLUSH_MODE;
export const WAIT_MS = Number(
  process.env.HYLLA_REALAPP_QUIT_FLUSH_WAIT_MS ?? "0",
);

export function declaredFor(phase: "before" | "after"): boolean {
  return (
    WEBDRIVER !== undefined &&
    DATA !== undefined &&
    CLI !== undefined &&
    FILE !== undefined &&
    (MODE === "storage" || MODE === "board") &&
    PHASE === phase
  );
}

/** What the first phase wrote, for the second to find. */
export type Made =
  | { mode: "storage"; key: string; value: string; quitAt: number }
  | {
      mode: "board";
      host: string;
      first: string;
      last: string;
      quitAt: number;
    };

/** Where the app writes AppKit's report on the quit's native input. */
const NATIVE_REPORT = path.join(
  tmpdir(),
  `hylla-quit-flush-native-${process.pid}.json`,
);
const QUIT_BUTTON = `[...document.querySelectorAll('[role="alertdialog"] button')].find((b) => b.textContent.trim() === "Quit")`;

/**
 * Starts a quit as a person does, the menu's Quit through AppKit, and waits
 * for "Quit Hylla?". Its Quit is not pressed yet.
 */
export async function askToQuit(wd: WebDriver): Promise<void> {
  await wd.nativeInput(NATIVE_REPORT, { kind: "quit_menu_item" });
  await wd.until(
    "Quit Hylla?",
    async () =>
      (await wd.run<boolean>(`return !!${QUIT_BUTTON};`)) ? true : null,
    20_000,
  );
}

/**
 * Runs `edit` in the page, if any, then presses "Quit Hylla?"'s Quit `wait`
 * ms later, in one script: nothing of the test's runs between them. The
 * answer may never come: the app may be gone.
 */
export async function answerQuit(
  wd: WebDriver,
  wait: number,
  edit = "",
): Promise<void> {
  await wd
    .runAsync(
      `const done = arguments[arguments.length - 1];
       ${edit}
       setTimeout(() => ${QUIT_BUTTON}.click(), arguments[0]);
       done(true);`,
      wait,
    )
    .catch(() => null);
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
): Promise<{ text: string; at: string } | null> {
  const read = await wd.invoke("hylla_draft_get", {
    request: { card_id: host },
  });
  if (!("ok" in read)) throw new Error(`draft_get: ${JSON.stringify(read)}`);
  return read.ok as { text: string; at: string } | null;
}

/** This device's own copy of `host`'s comment text, or `null`. */
export function deviceDraft(
  wd: WebDriver,
  host: string,
): Promise<string | null> {
  return wd.run<string | null>(
    "return localStorage.getItem(arguments[0]);",
    `hylla:field-draft:board-comment:${encodeURIComponent(host)}`,
  );
}
