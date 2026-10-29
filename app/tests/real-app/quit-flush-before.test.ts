import { writeFileSync } from "node:fs";
import { beforeAll, describe, it } from "vitest";
import { workWrite } from "../e2e/work-writes";
import { BOX, ORCH, openComment, openDriver } from "./links-relaunch";
import {
  answerQuit,
  appendToBox,
  askToQuit,
  boardDraft,
  declaredFor,
  FILE,
  type Made,
  MODE,
  WAIT_MS,
} from "./quit-flush";
import type { WebDriver } from "./webdriver";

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
    await wd.until(
      "the first words on the board",
      async () =>
        (await boardDraft(wd, host.node_id))?.text === first ? true : null,
      30_000,
    );
    await askToQuit(wd);
    const made: Made = {
      mode: "board",
      host: host.node_id,
      first,
      last,
      quitAt: Date.now() + WAIT_MS,
    };
    writeFileSync(FILE as string, JSON.stringify(made));
    // The last words go in as the question shows, so its Quit is pressed
    // well inside the wait before the board copy follows.
    await answerQuit(wd, WAIT_MS, appendToBox(BOX, " and the last ones"));
  }, 240_000);
});
