import { renameSync, writeFileSync } from "node:fs";
import { beforeAll, describe, expect, it } from "vitest";
import { workWrite } from "../e2e/work-writes";
import { BOX, DATA, ORCH, openComment, openDriver } from "./links-relaunch";
import {
  answerQuit,
  answerQuitAfterAnotherDevice,
  appendToBox,
  askToQuit,
  boardDraft,
  breakDraftSaves,
  declaredFor,
  FILE,
  type Made,
  MODE,
  notSavedSaid,
  quitAnyway,
  quitShot,
  REFUSED,
  type Refused,
  WAIT_MS,
} from "./quit-flush";
import type { WebDriver } from "./webdriver";

/** How many keys `burst` writes, as a busy page writes on every key. */
const BURST = 400;

// The first half of the quit proof; `quit-flush.ts` says how both run.
describe.skipIf(!declaredFor("before"))("before an answered quit", () => {
  let wd: WebDriver;

  beforeAll(async () => {
    wd = await openDriver();
  }, 60_000);

  it("writes, then the app quits", async () => {
    const stamp = `${Date.now().toString(36)}-${process.pid}`;
    if (MODE === "storage") {
      const key = `hylla:quit-flush-probe:${stamp}`;
      const made: Made = {
        mode: "storage",
        key,
        value: stamp,
        quitAt: Date.now() + WAIT_MS,
      };
      writeFileSync(FILE as string, JSON.stringify(made));
      // One script writes and quits: nothing else runs between them. The
      // answer never comes when the wait is 0: the app may be gone.
      await wd
        .runAsync(
          `const done = arguments[arguments.length - 1];
           localStorage.setItem(arguments[0], arguments[1]);
           setTimeout(() => window.__TAURI_INTERNALS__.invoke("app_quit"), arguments[2]);
           done(true);`,
          key,
          stamp,
          WAIT_MS,
        )
        .catch(() => null);
      return;
    }
    if (MODE === "burst") {
      const prefix = `hylla:quit-flush-burst:${stamp}:`;
      const made: Made = {
        mode: "burst",
        prefix,
        count: BURST,
        quitAt: Date.now() + WAIT_MS,
      };
      writeFileSync(FILE as string, JSON.stringify(made));
      // Each key written over a few times, as typing writes a field on every
      // key, the last write of the last key just before the quit.
      await wd
        .runAsync(
          `const done = arguments[arguments.length - 1];
           const [prefix, count, wait] = arguments;
           for (let round = 0; round < 3; round++) {
             for (let i = 0; i < count; i++) {
               localStorage.setItem(prefix + i, prefix + i + ":" + round + ":" + "x".repeat(200));
             }
           }
           setTimeout(() => window.__TAURI_INTERNALS__.invoke("app_quit"), wait);
           done(true);`,
          prefix,
          BURST,
          WAIT_MS,
        )
        .catch(() => null);
      return;
    }
    const mode = MODE as "board" | Refused;
    const host = workWrite("hylla_card_create", {
      card_id: `realapp-quit-flush-${stamp}`,
      author: ORCH,
      column: "backlog",
      title: `Host of a draft typed just before a quit ${stamp}`,
      body: "Its comment draft is typed into just before the app quits.",
    }) as { node_id: string };
    const first = `First words ${stamp}`;
    const last = `${first} and the last ones`;
    await openComment(wd, host.node_id);
    await wd.type(await wd.until("the box", () => wd.find(BOX)), first);
    // The board holds the first words: the last are the only ones owed.
    const held = await wd.until(
      "the first words on the board",
      async () => {
        const board = await boardDraft(wd, host.node_id);
        return board?.text === first ? board : null;
      },
      30_000,
    );
    const other =
      mode === "newer" ? `Another device's newer words ${stamp}` : undefined;
    if (mode === "offline" || mode === "lost") {
      await breakDraftSaves(wd, mode);
    }
    await askToQuit(wd);
    const made: Made = {
      mode,
      host: host.node_id,
      first,
      last,
      ...(other === undefined ? {} : { other }),
      quitAt: Date.now() + WAIT_MS,
    };
    // Written before the data folder moves: the file is in it.
    writeFileSync(FILE as string, JSON.stringify(made));
    const moved = `${DATA as string}.moved`;
    let away = false;
    if (mode === "readonly") {
      renameSync(DATA as string, moved);
      away = true;
    }
    let said: string | null = null;
    try {
      const edit = appendToBox(BOX, " and the last ones");
      if (other !== undefined) {
        await answerQuitAfterAnotherDevice(
          wd,
          edit,
          host.node_id,
          other,
          held.version,
        );
      } else {
        // The last words go in as the question shows, so its Quit is
        // pressed well inside the wait before the board copy follows.
        await answerQuit(wd, WAIT_MS, edit);
      }
      if (mode === "board") return;
      said = await refusedQuit(mode, stamp);
    } finally {
      // Never left moved: the relaunch and the harness's cleanup need it.
      if (away) renameSync(moved, DATA as string);
    }
    writeFileSync(FILE as string, JSON.stringify({ ...made, said }));
    await quitAnyway(wd);
  }, 240_000);

  /** What "Quit Hylla?" says it did not save, checked against `mode`. */
  async function refusedQuit(mode: Refused, stamp: string): Promise<string> {
    // The board could not take the last words: the question says so, and
    // the app is still open, until the person quits anyway.
    const said = await notSavedSaid(wd);
    await quitShot(wd, "not-saved");
    console.log(`QUIT_FLUSH_SAID mode=${mode} said=${JSON.stringify(said)}`);
    expect(said).toContain(
      `Your comment on “Host of a draft typed just before a quit ${stamp}”.`,
    );
    expect(said).toContain(
      {
        offline: "The board did not take it: the board cannot be reached",
        lost: "The board had not answered its save.",
        newer:
          "It changed on another device. The board keeps the other device's text; yours was not written over it.",
        readonly: "The board did not take it:",
      }[mode],
    );
    // The window layout lives in settings.db, in the moved folder too.
    if (mode === "readonly") expect(said).toContain("The window layout.");
    expect(said).toContain("only on this device");
    expect(REFUSED).toContain(mode);
    return said;
  }
});
