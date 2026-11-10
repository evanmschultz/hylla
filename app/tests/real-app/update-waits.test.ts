import { randomUUID } from "node:crypto";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { createConnection } from "node:net";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { BOX, openComment } from "./links-relaunch";
import { boardDraft } from "./quit-flush";
import { WebDriver } from "./webdriver";

/**
 * AN UPDATE NEVER DROPS AN UNSAVED FILE, ON THE REAL DESKTOP APP (DL-645
 * item 2), asked for the way an install asks: one request on the app's
 * update socket, carrying this launch's token. A file is opened and changed;
 * the request makes the app hold the update and say who asked, without
 * covering the file, and the asker hears it waits. "Not now" refuses the
 * request with the change still there. Asked again and saved, the update
 * goes on: the asker is answered yes, and the app quits.
 *
 * Nothing here raises the page's own events: the app's socket listener does.
 *
 * Opt-in, as every test that opens a window is
 * (`real_app_update_keeps_shells` runs it on an app of its own, and expects
 * the app to have quit when it ends). Without the app it reports SKIP.
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_HOME       the app's HOME, which its file list opens on
 *   HYLLA_REALAPP_DATA_DIR   the app's data directory, which holds its socket
 *   HYLLA_REALAPP_SHOTS      where screenshots go (optional; read them)
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const HOME = process.env.HYLLA_REALAPP_HOME;
const DATA = process.env.HYLLA_REALAPP_DATA_DIR;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;
const declared =
  WEBDRIVER !== undefined && HOME !== undefined && DATA !== undefined;

const ASKED_BY = "update waits test";
/** What `settle` in `src-tauri/src/update_now.rs` tells a waiting asker. */
const WAITING =
  "1 file has unsaved changes; the person was asked, and the update waits until they are saved";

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
  let report = "";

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
    report = path.join(root, "native-input.json");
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
    // would find nothing unsaved. Unsaved is this test's premise, so it says
    // so in the app's own settings.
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
    // The app has quit by the end; its WebDriver went with it.
    await wd?.close().catch(() => {});
    if (root) rmSync(root, { recursive: true, force: true });
  });

  /** The waiting panel's words, or null while it is not shown. */
  const waitingPanel = () =>
    wd.run<{ title: string; lines: string[]; covers: boolean } | null>(
      `const panel = document.querySelector('[data-testid="update-waiting"]');
       if (!panel) return null;
       const editor = document.querySelector(".cm-content");
       const box = editor?.getBoundingClientRect();
       const top = box && document.elementFromPoint(box.left + 10, box.top + 10);
       return {
         title: panel.querySelector("h2")?.textContent ?? "",
         lines: [...panel.querySelectorAll('[role="status"] p')].map((p) => p.textContent ?? ""),
         covers: !!top && !editor.contains(top),
       };`,
    );

  /** The page's answer to a request: held for the person, or gone straight on. */
  const pageAnswer = () =>
    wd.until(
      "the page to answer the update",
      () =>
        wd.run<string | null>(
          `if (document.querySelector('[data-testid="update-waiting"]')) return "held";
           if (document.querySelector('[data-testid="updating-notice"]')) return "went on, as if nothing were unsaved";
           return null;`,
        ),
      20_000,
    );

  /** axe-core, run inside the real WKWebView on `selector`. */
  async function axe(selector: string): Promise<unknown[]> {
    const require = createRequire(import.meta.url);
    const source = readFileSync(require.resolve("axe-core/axe.min.js"), "utf8");
    await wd.run(`${source}; return true;`);
    return wd.runAsync<unknown[]>(
      `const done = arguments[arguments.length - 1];
       window.axe.run(document.querySelector(arguments[0]), arguments[1])
         .then((r) => done(r.violations.map((v) => ({ id: v.id, nodes: v.nodes.map((n) => n.html) }))))
         .catch((e) => done([{ id: "axe failed", nodes: [String(e)] }]));`,
      selector,
      {
        runOnly: {
          type: "tag",
          values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"],
        },
      },
    );
  }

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
   * from the same state the update reads. The editor shows a keystroke
   * before that state has it, and a request asked in between finds nothing
   * unsaved and quits the app. Then checks nothing saved it meanwhile, so a
   * quit after this is the app's own fault, never the test's timing.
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

  it("holds a socket request while the file is unsaved, refuses it on Not now, and quits once saved", async () => {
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
      window.__updateRecoveryFault = { writes: 0 };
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
    ).toMatchObject({ ok: false });
    await wd.until("the recovery warning dismissed", async () =>
      (await wd.find('[data-testid="updating-notice"]')) === null ? true : null,
    );
    expect(
      await wd.run<string>(
        "return document.querySelector(arguments[0]).value;",
        BOX,
      ),
    ).toBe(words);
    expect(outcomes()).toEqual(["accepted", "waiting", "declined"]);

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

    // Asked on the socket: the app holds the update, and the asker hears so.
    const first = askToUpdate();
    expect(await pageAnswer()).toBe("held");
    await wd.until("the asker to hear it waits", async () =>
      first.waiting.length > 0 ? true : null,
    );
    expect(first.waiting[0]).toBe(WAITING);
    expect(await waitingPanel()).toEqual({
      title: "Hylla wants to update",
      lines: [
        `Asked by ${ASKED_BY}.`,
        "1 file has unsaved changes.",
        "Save them, and the update goes on.",
        "Your terminals keep running.",
      ],
      covers: false,
    });
    expect(await axe('[data-testid="update-waiting"]')).toEqual([]);
    await shot("update-waits-1-unsaved");

    // Not now: the asker is refused, and the change is still there to save.
    const notNow = await wd.until("Not now", async () =>
      (await wd.run<boolean>(
        `const b = [...document.querySelectorAll('[data-testid="update-waiting"] button')]
           .find((b) => b.textContent === "Not now");
         b?.setAttribute("data-realapp-not-now", "");
         return !!b;`,
      ))
        ? wd.find("[data-realapp-not-now]")
        : null,
    );
    await wd.click(notNow);
    expect(
      await within("the refusal after Not now", REPLY_MS, first.reply),
    ).toEqual({
      ok: false,
      pid: null,
      notice_shown: null,
      error: "the person chose not to update now: 1 file has unsaved changes",
    });
    await wd.until("the panel to go", async () =>
      (await waitingPanel()) === null ? true : null,
    );
    // With auto save off, the change is still there, unsaved, to save.
    await editorHas("edited");
    expect(readFileSync(file, "utf8")).toBe("first line\n");
    expect(outcomes()).toEqual([
      "accepted",
      "waiting",
      "declined",
      "accepted",
      "waiting",
      "declined",
    ]);

    // Changed again and asked again, then saved: the asker is answered yes,
    // and the app quits.
    await wd.type(editor, "again ");
    await editorHas("again");
    await untilUnsaved("first line\n");
    const second = askToUpdate();
    expect(await pageAnswer()).toBe("held");
    await wd.until("the asker to hear it waits again", async () =>
      second.waiting.length > 0 ? true : null,
    );
    await wd.nativeInput(report, {
      kind: "command_key",
      chars: "s",
      key_code: 1,
    });
    await warning();
    await shot("update-recovery-before-continue");
    await wd.run(`
      [...document.querySelectorAll('[data-testid="updating-notice"] button')]
        .find((button) => button.textContent.trim() === "Continue").click();
      return true;
    `);
    const answer = await within(
      "the yes after Continue accepted the recovery loss",
      REPLY_MS,
      second.reply,
    );
    expect(answer).toMatchObject({ ok: true, notice_shown: true, error: null });
    const pid = answer.pid as number;
    expect(pid).toBeGreaterThan(0);
    expect(readFileSync(file, "utf8")).toContain("again");
    const deadline = Date.now() + 30_000;
    while (alive(pid) && Date.now() < deadline) {
      await new Promise((r) => setTimeout(r, 200));
    }
    expect(alive(pid)).toBe(false);
    expect(outcomes().slice(6)).toEqual(["accepted", "waiting", "quitting"]);
  }, 180_000);
});
