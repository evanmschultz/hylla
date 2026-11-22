import { randomUUID } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createConnection } from "node:net";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { BOX, openComment } from "./links-relaunch";
import { boardDraft, deviceDraft } from "./quit-flush";
import { WebDriver } from "./webdriver";

/**
 * AN UPDATE NEVER DROPS UNSAVED WORK, ON THE REAL DESKTOP APP, asked for the
 * way an install asks: one request on the app's update socket, carrying this
 * launch's token.
 *
 * A draft the device could not keep holds the update: the notice names it,
 * the asker hears it waits, and "Not now" refuses the request with the words
 * still there. A file with unsaved changes holds nothing: asked with one
 * open, the update goes on with no question, the asker is answered yes with
 * no waiting line, the app quits, and the file on disk is as it was. What the
 * update kept is read by `update-waits-after.test.ts`, on the app opened
 * again.
 *
 * Nothing here raises the page's own events: the app's socket listener does.
 *
 * Opt-in, as every test that opens a window is
 * (`real_app_update_keeps_shells` runs it on an app of its own, expects the
 * app to have quit when it ends, and opens it again). Without the app it
 * reports SKIP.
 *
 *   HYLLA_REALAPP_WEBDRIVER          the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_HOME               the app's HOME, which its file list opens on
 *   HYLLA_REALAPP_DATA_DIR           the app's data directory, which holds its socket
 *   HYLLA_REALAPP_UPDATE_WAITS_FILE  where this writes what it made, for the
 *                                    spec that runs on the app opened again
 *   HYLLA_REALAPP_SHOTS              where screenshots go (optional; read them)
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const HOME = process.env.HYLLA_REALAPP_HOME;
const DATA = process.env.HYLLA_REALAPP_DATA_DIR;
const MADE = process.env.HYLLA_REALAPP_UPDATE_WAITS_FILE;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;
const declared =
  WEBDRIVER !== undefined &&
  HOME !== undefined &&
  DATA !== undefined &&
  MADE !== undefined;

const ASKED_BY = "update waits test";
/** What `settle` in `src-tauri/src/update_now.rs` tells a waiting asker. */
const WAITING =
  /^\d+ drafts? could not be kept; the person was asked, and the update waits for their choice$/;
/** Its refusal once the person says not now to a held update. */
const NOT_NOW =
  /^the person chose not to update now: \d+ drafts? could not be kept$/;

/** One update request on the app's socket, as an install sends it. */
type Asked = {
  /** Each "waiting" line the app sent so far. */
  waiting: string[];
  /** The app's one answer. */
  reply: Promise<Record<string, unknown>>;
};

function askToUpdate(): Asked {
  const dir = DATA as string;
  const token = readFileSync(path.join(dir, "app-control.token"), "utf8");
  const socket = createConnection(path.join(dir, "app-control.sock"));
  const waiting: string[] = [];
  const reply = new Promise<Record<string, unknown>>((resolve, reject) => {
    let pending = "";
    let answered = false;
    socket.setEncoding("utf8");
    socket.on("data", (chunk: string) => {
      pending += chunk;
      for (
        let at = pending.indexOf("\n");
        at >= 0;
        at = pending.indexOf("\n")
      ) {
        const line = JSON.parse(pending.slice(0, at));
        pending = pending.slice(at + 1);
        if (typeof line.waiting === "string") {
          waiting.push(line.waiting);
          continue;
        }
        answered = true;
        resolve(line);
        socket.end();
      }
    });
    socket.on("error", reject);
    socket.on("close", () => {
      if (!answered)
        reject(
          new Error(`no answer before the socket closed; waiting ${waiting}`),
        );
    });
  });
  socket.write(
    `${JSON.stringify({
      action: "update_now",
      token,
      requester: ASKED_BY,
      notice_ms: 5000,
    })}\n`,
  );
  return { waiting, reply };
}

/** How long the app may take to answer an asker once the person has acted. */
const REPLY_MS = 20_000;

/**
 * `promise`, or a failure naming `step` once `ms` pass: a step that never
 * answers fails as itself, never as the whole test's timeout.
 */
async function within<T>(
  step: string,
  ms: number,
  promise: Promise<T>,
): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, reject) => {
    timer = setTimeout(
      () => reject(new Error(`${step}: no answer within ${ms} ms`)),
      ms,
    );
  });
  try {
    return await Promise.race([promise, late]);
  } finally {
    clearTimeout(timer);
  }
}

function alive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

/** Every audit record's outcome, in order. */
function outcomes(): string[] {
  return readFileSync(
    path.join(DATA as string, "app-control-audit.jsonl"),
    "utf8",
  )
    .split("\n")
    .filter((l) => l.trim())
    .map((l) => JSON.parse(l).outcome as string);
}

describe.skipIf(!declared)("an update with a file unsaved", () => {
  let wd: WebDriver;
  let root = "";
  let file = "";

  async function shot(name: string): Promise<void> {
    if (!SHOTS) return;
    mkdirSync(SHOTS, { recursive: true });
    writeFileSync(path.join(SHOTS, `${name}.png`), await wd.screenshot());
  }

  beforeAll(async () => {
    root = path.join(HOME as string, `update-${randomUUID().slice(0, 8)}`);
    mkdirSync(root, { recursive: true });
    file = path.join(root, "notes.txt");
    writeFileSync(file, "first line\n");
    wd = await WebDriver.open(WEBDRIVER as string);
    await wd.until("the IPC bridge in the page", async () =>
      (await wd.run<boolean>(
        "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
      ))
        ? true
        : null,
    );
    // The shipped auto save also saves when the window loses focus, and this
    // window, behind the developer's work, loses it whenever another app's
    // window moves: the file would be saved under the test, and the update
    // would have no unsaved file to keep. Unsaved is this test's premise, so
    // it says so in the app's own settings.
    const off = await wd.invoke("hylla_app_store_set", {
      store: "settings",
      key: "editorAutoSaveMode",
      value: "off",
    });
    expect(off, "auto save turned off").toHaveProperty("ok");
    expect(
      await wd.invoke("plugin:event|emit", {
        event: "hylla://prefs-changed",
        payload: { key: "editorAutoSaveMode", value: "off" },
      }),
      "the windows told",
    ).toHaveProperty("ok");
  }, 60_000);

  afterAll(async () => {
    // The app has quit by the end; its WebDriver went with it. The file
    // stays for the spec that runs on the app opened again, which removes it.
    await wd?.close().catch(() => {});
  });

  const editorHas = (text: string) =>
    wd.until(`"${text}" in the editor`, async () =>
      (await wd.run<boolean>(
        `return [...document.querySelectorAll(".cm-content")].some((c) => c.textContent.includes(${JSON.stringify(text)}));`,
      ))
        ? true
        : null,
    );

  /**
   * Waits until the app itself counts the file as unsaved: the tab says so,
   * from the same state the recovery copy reads. The editor shows a
   * keystroke before that state has it, and a request asked in between
   * keeps no copy. Then checks nothing saved it meanwhile, so the update
   * that follows has an unsaved file to keep.
   */
  async function untilUnsaved(onDisk: string): Promise<void> {
    await wd.until("the tab to say the file is unsaved", async () =>
      (await wd.run<boolean>(
        `return [...document.querySelectorAll(".sr-only")].some((s) =>
           s.textContent === "Unsaved changes" && s.parentElement?.textContent.includes("notes.txt"));`,
      ))
        ? true
        : null,
    );
    expect(
      readFileSync(file, "utf8"),
      "the file was saved before the update was asked",
    ).toBe(onDisk);
  }

  it("holds a socket request for a draft it could not keep, refuses it on Not now, and with a file unsaved keeps a copy and quits unasked", async () => {
    // Sent where the board's own composer sends a new card: its declared
    // default recipients, never the person writing, who is refused as a
    // recipient of their own card.
    const board = (await wd.invoke("hylla_kanban_board")) as {
      ok?: { columns: { name: string }[]; recipients_default?: string[] };
    };
    expect(board, `board read: ${JSON.stringify(board)}`).toHaveProperty("ok");
    const to = board.ok?.recipients_default ?? [];
    expect(to, "the board declares whom a new card goes to").not.toEqual([]);
    expect(to, "the writer is never their own recipient").not.toContain(
      "developer",
    );
    const made = await wd.invoke("hylla_card_create", {
      request: {
        key: `update-recovery-${randomUUID()}`,
        title: "Update recovery refusal",
        body: "A comment whose device copy cannot be kept.",
        column: board.ok?.columns[0]?.name,
        to,
      },
    });
    expect(
      made,
      `recovery card creation: ${JSON.stringify(made)}`,
    ).toHaveProperty("ok");
    const host = (made as { ok: { node_id: string } }).ok.node_id;
    await openComment(wd, host);
    const words = `Recovery refusal ${randomUUID()}`;
    // Only the external IPC write is refused; the production drain and UI run unchanged.
    await wd.run(`
      const original = window.fetch.bind(window);
      const write = window.__TAURI_INTERNALS__.convertFileSrc("hylla_recovery_write", "ipc");
      window.__updateRecoveryFault = {
        writes: 0,
        lift: () => { window.fetch = original; },
      };
      window.fetch = (input, options) => {
        if (input !== write) return original(input, options);
        window.__updateRecoveryFault.writes++;
        return Promise.resolve(new Response(JSON.stringify("recovery disk unavailable (test fault)"), {
          headers: { "Content-Type": "application/json", "Tauri-Response": "error" },
        }));
      };
      return true;
    `);
    await wd.type(await wd.until("the comment box", () => wd.find(BOX)), words);
    await wd.until("the board copy before the recovery refusal", async () =>
      (await boardDraft(wd, host))?.text === words ? true : null,
    );
    await wd.until("the recovery write refused at IPC", async () =>
      (await wd.run<number>("return window.__updateRecoveryFault.writes;")) > 0
        ? true
        : null,
    );
    const warning = async () => {
      const said = await wd.until(
        "the update's recovery-loss alert and choices",
        () =>
          wd.run<string | null>(`
          const panel = document.querySelector('[data-testid="updating-notice"]');
          const alert = panel?.querySelector('[data-testid="update-drafts-not-saved"][role="alert"]');
          const buttons = [...(panel?.querySelectorAll("button") ?? [])];
          const ready = ["Continue", "Not now"].every((text) =>
            buttons.some((button) => button.textContent.trim() === text && !button.disabled));
          return alert && ready ? alert.textContent : null;
        `),
      );
      expect(said).toContain(
        `This device's draft (comment/${encodeURIComponent(host)})`,
      );
      expect(said).toContain("recovery disk unavailable (test fault)");
      expect(said).toContain("These words may be lost if you continue");
      await shot("update-recovery-not-saved");
    };
    const recovery = askToUpdate();
    await warning();
    await wd.until("the recovery request held natively", async () =>
      recovery.waiting.length > 0 ? true : null,
    );
    expect(recovery.waiting[0]).toMatch(WAITING);
    await wd.run(`
      [...document.querySelectorAll('[data-testid="updating-notice"] button')]
        .find((button) => button.textContent.trim() === "Not now").click();
      return true;
    `);
    expect(
      await within(
        "the recovery refusal after Not now",
        REPLY_MS,
        recovery.reply,
      ),
    ).toMatchObject({ ok: false, error: expect.stringMatching(NOT_NOW) });
    await wd.until("the recovery warning dismissed", async () =>
      (await wd.find('[data-testid="updating-notice"]')) === null ? true : null,
    );
    const boxValue = () =>
      wd.run<string>("return document.querySelector(arguments[0]).value;", BOX);
    expect(await boxValue()).toBe(words);
    expect(outcomes()).toEqual(["accepted", "waiting", "declined"]);

    // The store answers again, and the comment's words are kept on this
    // device: from here only the file is unsaved.
    await wd.run("window.__updateRecoveryFault.lift(); return true;");
    await wd.type(
      await wd.until("the comment box", () => wd.find(BOX)),
      " kept",
    );
    await wd.until(
      "the comment's device copy once the store answers",
      async () => {
        const value = await boxValue();
        if (value === words) return null;
        try {
          return (await deviceDraft(wd, host)) === value ? true : null;
        } catch {
          // No record yet: the write has not answered.
          return null;
        }
      },
    );

    await wd.press("");
    await wd.until("the card detail closed before editing a file", async () =>
      (await wd.find('[data-testid="kanban-card-detail"]')) === null
        ? true
        : null,
    );
    const TREE_ROW = (p: string) => `[role="tree"] [data-fs-path="${p}"]`;
    await wd.click(
      await wd.until(
        "this run's folder in the file list",
        () => wd.find(TREE_ROW(root)),
        30_000,
      ),
    );
    await wd.click(await wd.until("the file", () => wd.find(TREE_ROW(file))));
    await editorHas("first line");
    const editor = await wd.until("the editor", () => wd.find(".cm-content"));
    await wd.type(editor, "edited ");
    await editorHas("edited");
    await untilUnsaved("first line\n");

    // Written before the app quits: the spec on the app opened again reads
    // which file to look for.
    writeFileSync(MADE as string, JSON.stringify({ root, file }));

    // Asked on the socket with the file unsaved: nothing is asked. The update
    // keeps a recovery copy and goes on, the asker is answered yes with no
    // waiting line, and the app quits with the file on disk as it was.
    const unsaved = askToUpdate();
    const answer = await within(
      "the yes with a file unsaved",
      REPLY_MS,
      unsaved.reply,
    );
    expect(answer).toMatchObject({ ok: true, notice_shown: true, error: null });
    expect(unsaved.waiting, "an unsaved file held the update").toEqual([]);
    const pid = answer.pid as number;
    expect(pid).toBeGreaterThan(0);
    const deadline = Date.now() + 30_000;
    while (alive(pid) && Date.now() < deadline) {
      await new Promise((r) => setTimeout(r, 200));
    }
    expect(alive(pid)).toBe(false);
    expect(
      readFileSync(file, "utf8"),
      "the update wrote the unsaved text to the file",
    ).toBe("first line\n");
    expect(outcomes().slice(3)).toEqual(["accepted", "quitting"]);
  }, 180_000);
});
