import { mkdirSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { WebDriver } from "./webdriver";

/**
 * A DRAFT WITH A PICKED LINK SURVIVES AN APP RELAUNCH (DL-576), on the real
 * desktop app: its text and its link come back, and a new pick takes a new
 * key, never the kept link's. Two specs on one data dir, home and bundle id:
 *
 *   links-relaunch-before.test.ts  picks a link into a comment's draft,
 *                                  writes what it made to the relaunch file,
 *                                  then quits the app as it quits
 *   links-relaunch-after.test.ts   on the app launched again: the draft is
 *                                  whole, a new pick is r2, and Send carries
 *                                  both links
 *
 * `real_app_links_draft_survives_a_relaunch` (`src-tauri/tests/
 * real_app_board_specs.rs`) runs both, relaunching between them. By hand:
 * run `lanes.py app <job> --wdio` again between them, never `release`, which
 * deletes the data the relaunch is to keep.
 *
 *   HYLLA_REALAPP_WEBDRIVER, _DATA_DIR, _CLI, _HOME, _SHOTS  as links.test.ts
 *   HYLLA_REALAPP_LINKS_RELAUNCH        `before` or `after`, the phase
 *   HYLLA_REALAPP_LINKS_RELAUNCH_FILE   what the first phase made, for the
 *                                       second to read
 */

export const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
export const DATA = process.env.HYLLA_REALAPP_DATA_DIR;
export const CLI = process.env.HYLLA_REALAPP_CLI;
const HOME = process.env.HYLLA_REALAPP_HOME;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;
export const RELAUNCH = process.env.HYLLA_REALAPP_LINKS_RELAUNCH;
export const RELAUNCH_FILE = process.env.HYLLA_REALAPP_LINKS_RELAUNCH_FILE;

/** Whether this run has an app and the phase `phase` to run on it. */
export function declaredFor(phase: "before" | "after"): boolean {
  return (
    WEBDRIVER !== undefined &&
    DATA !== undefined &&
    CLI !== undefined &&
    HOME !== undefined &&
    RELAUNCH_FILE !== undefined &&
    RELAUNCH === phase
  );
}

export const ORCH = "realapp-orchestrator";
/** AppKit's virtual key for `[`. */
const KVK_LEFT_BRACKET = 33;
/** Where the app writes AppKit's report on a native key. */
const NATIVE_REPORT = path.join(
  tmpdir(),
  `hylla-links-relaunch-native-${process.pid}.json`,
);
const DETAIL = '[data-testid="kanban-card-detail"]';
export const FORM = '[data-testid="kanban-comment-form"]';
export const BOX = `${FORM} textarea`;
const QUERY = `${FORM} [data-link-picker] [role="combobox"]`;

/** What the first phase made, for the second to find. */
export type Made = {
  host: string;
  first: string;
  second: string;
  stamp: string;
};

/** A session on the app, once its page can call the desktop. */
export async function openDriver(): Promise<WebDriver> {
  // `workWrite` serves the work graph the app reads.
  process.env.HYLLA_WORK_DB = path.join(DATA as string, "work.db");
  process.env.HYLLA_E2E_HYLLA_BIN = CLI;
  const wd = await WebDriver.open(WEBDRIVER as string);
  await wd.until("the IPC bridge in the page", async () =>
    (await wd.run<boolean>(
      "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
    ))
      ? true
      : null,
  );
  return wd;
}

export async function shot(wd: WebDriver, name: string): Promise<void> {
  if (!SHOTS) return;
  mkdirSync(SHOTS, { recursive: true });
  writeFileSync(
    path.join(SHOTS, `relaunch-${RELAUNCH}-${name}.png`),
    await wd.screenshot(),
  );
}

/** Opens `cardId` from the board, its comment box unfolded. */
export async function openComment(
  wd: WebDriver,
  cardId: string,
): Promise<void> {
  if (!(await wd.find("[data-board-page]"))) {
    await wd.click(await wd.hyllaTab("Board"));
  }
  await wd.click(
    await wd.until(
      "the card on the board",
      () => wd.find(`[data-board-card-id="${cardId}"]`),
      30_000,
    ),
  );
  await wd.until("the card open", async () =>
    (await wd.run<string | null>(
      `return document.querySelector(arguments[0])?.dataset.cardId ?? null;`,
      DETAIL,
    )) === cardId
      ? true
      : null,
  );
  const fold = await wd.until("the comment box's fold or box", () =>
    wd.run<string | null>(
      `const f = document.querySelector(arguments[0] + ' [data-testid="composer-fold"]');
       const body = document.querySelector(arguments[0] + ' [data-composer-body]');
       if (!f && !body) return null;
       return f && body && body.hidden ? "folded" : "open";`,
      FORM,
    ),
  );
  if (fold === "folded") {
    await wd.click(
      (await wd.find(`${FORM} [data-testid="composer-fold"]`)) as string,
    );
  }
  await wd.until("the comment box", () => wd.find(BOX));
}

/** `[[` at the box's end, `title` asked, and Return on its row. */
export async function pickCard(wd: WebDriver, title: string): Promise<void> {
  await wd.run(
    `const b = document.querySelector(arguments[0]);
     b.focus();
     b.setSelectionRange(b.value.length, b.value.length);
     return true;`,
    BOX,
  );
  for (let i = 0; i < 2; i++) {
    await wd.nativeInput(NATIVE_REPORT, {
      kind: "key",
      chars: "[",
      key_code: KVK_LEFT_BRACKET,
      window: "main",
    });
  }
  await wd.type(
    await wd.until("the picker's query", () => wd.find(QUERY), 30_000),
    title,
  );
  await wd.until(
    `${title}, chosen`,
    () =>
      wd.run<boolean | null>(
        `const q = document.querySelector(arguments[0]);
         const o = q && document.getElementById(q.getAttribute("aria-activedescendant") ?? "");
         return (o && o.textContent.includes(arguments[1]) && !document.querySelector(arguments[2])) || null;`,
        QUERY,
        title,
        // An older query's rows, on which Return picks nothing.
        '[data-link-picker] [role="listbox"][aria-busy="true"]',
      ),
    30_000,
  );
  await wd.press(""); // Return
  await wd.until("the picker closed", async () =>
    (await wd.find("[data-link-picker]")) === null ? true : null,
  );
}

/** The words of each picked link the comment box shows marked, in order. */
export function shownLinks(wd: WebDriver): Promise<string[]> {
  return wd.run<string[]>(
    `return [...document.querySelectorAll(arguments[0] + " [data-link-shown]")].map((m) => m.textContent);`,
    FORM,
  );
}

/** The links kept on this device for `host`'s drafts, as `[key, card id]`. */
export async function keptLinks(
  wd: WebDriver,
  host: string,
): Promise<[string, string][]> {
  const read = await wd.invoke("hylla_recovery_load");
  if (!("ok" in read)) {
    throw new Error(`recovery_load: ${JSON.stringify(read)}`);
  }
  const loaded = read.ok as {
    records: { key: string; body: { links?: string } }[];
    unreadable: unknown[];
  };
  if (!Array.isArray(loaded.records) || !Array.isArray(loaded.unreadable)) {
    throw new Error(`malformed recovery_load: ${JSON.stringify(loaded)}`);
  }
  if (loaded.unreadable.length > 0) {
    throw new Error(
      `unreadable recovery records: ${JSON.stringify(loaded.unreadable)}`,
    );
  }
  const key = `comment/${encodeURIComponent(host)}`;
  const records = loaded.records.filter((record) => record.key === key);
  if (records.length > 1) throw new Error(`duplicate recovery record: ${key}`);
  const raw = records[0]?.body.links;
  if (!raw) return [];
  const links = JSON.parse(raw) as { key: string; target: { id?: string } }[];
  return links.map((link) => [link.key, link.target.id ?? ""]);
}
