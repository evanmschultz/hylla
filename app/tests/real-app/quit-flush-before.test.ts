import { renameSync, writeFileSync } from "node:fs";
import { beforeAll, describe, expect, it } from "vitest";
import { workWrite } from "../e2e/work-writes";
import {
  BOX,
  DATA,
  FORM,
  ORCH,
  openComment,
  openDriver,
  pickCard,
} from "./links-relaunch";
import {
  answerQuit,
  answerQuitAfterAnotherDevice,
  appendToBox,
  askToQuit,
  boardDraft,
  breakDraftSaves,
  DEVICE_HOLD_MS,
  DRAFT_MODES,
  type DraftMode,
  declaredFor,
  deviceDraft,
  FILE,
  holdRecoveryWrites,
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
/** How many boxes the `drafts-*` modes type into. */
const DRAFT_BOXES = 3;
/** How many times each `drafts-*` mode writes the page's own busy keys. */
const BUSY_ROUNDS: Record<DraftMode, number> = {
  "drafts-burst": 1,
  "drafts-quiet": 0,
  "drafts-kill": 0,
  "drafts-last": 3,
  "drafts-last-1": 1,
  "drafts-last-0": 0,
  "drafts-last-kill": 3,
};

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
    if ((DRAFT_MODES as readonly string[]).includes(MODE ?? "")) {
      await draftBoxes(MODE as DraftMode, stamp);
      return;
    }
    if (MODE === "device") {
      await heldDeviceBox(stamp);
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
      said = await refusedQuit(mode, stamp, host.node_id);
    } finally {
      // Never left moved: the relaunch and the harness's cleanup need it.
      if (away) renameSync(moved, DATA as string);
    }
    if (mode === "readonly") {
      // Cancel rejects the warned loss; a new edit must prove both stores work again.
      await wd.run(`
        const cancel = [...document.querySelectorAll('[role="alertdialog"] button')]
          .find((button) => button.textContent.trim() === "Cancel");
        if (!cancel) throw new Error("the loss warning has no Cancel choice");
        cancel.click();
        return true;
      `);
      await wd.until("the warned quit cancelled", async () =>
        (await wd.find('[role="alertdialog"]')) === null ? true : null,
      );
      made.last += " after the directory returned";
      await wd.run(
        `${appendToBox(BOX, " after the directory returned")} return true;`,
      );
      await wd.until(
        "both copies drained after restoring the directory",
        async () => {
          const board = await boardDraft(wd, host.node_id);
          const device = await deviceDraft(wd, host.node_id);
          return board?.text === made.last && device === made.last
            ? true
            : null;
        },
        30_000,
      );
      made.restoredDrain = true;
      made.quitAt = Date.now() + WAIT_MS;
      writeFileSync(FILE as string, JSON.stringify({ ...made, said }));
      await askToQuit(wd);
      await answerQuit(wd, WAIT_MS);
      return;
    }
    writeFileSync(FILE as string, JSON.stringify({ ...made, said }));
    await quitAnyway(wd);
  }, 240_000);

  /**
   * Types into `DRAFT_BOXES` comment boxes, each with words and a picked link
   * that share one tag, while every draft save to the board fails, so only
   * this device's copy can hold them. Then the app ends as `mode` says.
   */
  async function draftBoxes(mode: DraftMode, stamp: string): Promise<void> {
    const boxes: Extract<Made, { mode: DraftMode }>["boxes"] = [];
    await breakDraftSaves(wd, "offline");
    let waitedForKept = false;
    for (let i = 0; i < DRAFT_BOXES; i++) {
      const link = `Draft link ${stamp} ${i}`;
      const target = workWrite("hylla_card_create", {
        card_id: `realapp-draft-link-${stamp}-${i}`,
        author: ORCH,
        column: "backlog",
        title: link,
        body: "Picked into a draft box.",
      }) as { node_id: string };
      const host = workWrite("hylla_card_create", {
        card_id: `realapp-draft-box-${stamp}-${i}`,
        author: ORCH,
        column: "backlog",
        title: `Draft box ${stamp} ${i}`,
        body: "Its comment draft is typed into, then the app ends.",
      }) as { node_id: string };
      const words = `Box ${i} ${stamp}: `;
      await openComment(wd, host.node_id);
      await wd.type(await wd.until("the box", () => wd.find(BOX)), words);
      await pickCard(wd, link);
      const text = `${words}${link}`;
      await wd.until("the box's words and link", async () =>
        (await wd.run<string>(
          "return document.querySelector(arguments[0]).value;",
          BOX,
        )) === text
          ? true
          : null,
      );
      // Where the page says a box's words are kept on this device, the app
      // ends only after it says so; where it says nothing, at once.
      const kept = await wd.run<string | null>(
        "return document.querySelector(arguments[0])?.dataset.deviceKept ?? null;",
        FORM,
      );
      if (kept !== null) {
        waitedForKept = true;
        await wd.until("the box's words kept on this device", async () =>
          (await wd.run<string | null>(
            "return document.querySelector(arguments[0])?.dataset.deviceKept ?? null;",
            FORM,
          )) === "true"
            ? true
            : null,
        );
      }
      boxes.push({
        host: host.node_id,
        storedText: `${words}[${link}](./ref/r1)`,
        shownText: text,
        link: {
          key: "r1",
          title: link,
          target: { kind: "card", id: target.node_id },
        },
      });
    }
    const rounds = BUSY_ROUNDS[mode];
    const busy =
      rounds === 0
        ? undefined
        : { prefix: `hylla:quit-flush-busy:${stamp}:`, count: BURST, rounds };
    // The open box is the last one; in the `drafts-last*` modes its last
    // words are typed in the same script that ends the app, or just before
    // the harness kills it.
    const typeLast = mode.startsWith("drafts-last");
    const quits = mode !== "drafts-kill" && mode !== "drafts-last-kill";
    const last = ` and the last ones ${stamp}`;
    if (typeLast) {
      boxes[boxes.length - 1].storedText += last;
      boxes[boxes.length - 1].shownText += last;
    }
    const report = (typedAt: number) => {
      const made: Made = { mode, boxes, waitedForKept, typedAt, busy };
      writeFileSync(FILE as string, JSON.stringify(made));
    };
    report(Date.now());
    console.log(
      `QUIT_FLUSH_DRAFTS mode=${mode} boxes=${boxes.length} waited_for_kept=${waitedForKept} busy_rounds=${rounds} quits=${quits}`,
    );
    if (mode === "drafts-kill") return; // the harness kills the app
    if (quits) await askToQuit(wd);
    await wd.runAsync(
      `const done = arguments[arguments.length - 1];
         const [prefix, count, rounds, typeLast, quits] = arguments;
         for (let round = 0; round < rounds; round++) {
           for (let i = 0; i < count; i++) {
             localStorage.setItem(prefix + i, prefix + i + ":" + round + ":" + "x".repeat(200));
           }
         }
         if (typeLast) { ${appendToBox(BOX, last)} }
         if (quits) {
           const quit = [...document.querySelectorAll('[role="alertdialog"] button')]
             .find((button) => button.textContent.trim() === "Quit");
           if (!quit) throw new Error("the native quit question has no Quit button");
           quit.click();
         }
         done(true);`,
      busy?.prefix ?? "",
      BURST,
      rounds,
      typeLast,
      quits,
    );
    // Offline board copies need a loss decision; device copies must drain first.
    if (quits) {
      const said = await notSavedSaid(wd);
      expect(said).toContain("only on this device");
      expect(said).not.toContain("This device's draft (");
      await quitShot(wd, "not-saved");
      await quitAnyway(wd);
    }
    // The kill's gap is counted from the last write, not from the boxes.
    if (!quits) report(Date.now());
  }

  /**
   * Types into a comment box with every recovery-store write held at the
   * page's IPC (`holdRecoveryWrites`), proves the hold delays a real write,
   * then types the last words and presses "Quit Hylla?"'s Quit in one
   * script. Only a quit that waits for the store's answer keeps them.
   */
  async function heldDeviceBox(stamp: string): Promise<void> {
    const host = workWrite("hylla_card_create", {
      card_id: `realapp-quit-device-${stamp}`,
      author: ORCH,
      column: "backlog",
      title: `Host of a draft kept on this device ${stamp}`,
      body: "Its comment draft is typed into just before the app quits.",
    }) as { node_id: string };
    const first = `First words ${stamp}`;
    const middle = `${first} and the middle ones`;
    const last = `${middle} and the last ones`;
    await openComment(wd, host.node_id);
    await wd.type(await wd.until("the box", () => wd.find(BOX)), first);
    await wd.until(
      "the first words on this device",
      async () =>
        (await deviceDraft(wd, host.node_id)) === first ? true : null,
      30_000,
    );
    await holdRecoveryWrites(wd, DEVICE_HOLD_MS);
    // The hold must delay a real write, or the quit below proves nothing.
    await wd.run(`${appendToBox(BOX, " and the middle ones")} return true;`);
    await new Promise((r) => setTimeout(r, DEVICE_HOLD_MS / 3));
    expect(
      await wd.run<number>("return window.__quitFlushHold.held;"),
    ).toBeGreaterThan(0);
    expect(await deviceDraft(wd, host.node_id)).toBe(first);
    await wd.until(
      "the middle words on this device once the hold lets them go",
      async () =>
        (await deviceDraft(wd, host.node_id)) === middle ? true : null,
      30_000,
    );
    await askToQuit(wd);
    const made: Made = {
      mode: "device",
      host: host.node_id,
      middle,
      last,
      quitAt: Date.now(),
    };
    writeFileSync(FILE as string, JSON.stringify(made));
    console.log(
      `QUIT_FLUSH_DEVICE hold_ms=${DEVICE_HOLD_MS} host=${host.node_id}`,
    );
    // The last words and Quit in one script, nothing of the test's between.
    await answerQuit(wd, 0, appendToBox(BOX, " and the last ones"));
  }

  /** What "Quit Hylla?" says it did not save, checked against `mode`. */
  async function refusedQuit(
    mode: Refused,
    stamp: string,
    host: string,
  ): Promise<string> {
    // The board could not take the last words: the question says so, and
    // the app is still open, until the person quits anyway.
    const said = await notSavedSaid(wd);
    await quitShot(wd, "not-saved");
    console.log(`QUIT_FLUSH_SAID mode=${mode} said=${JSON.stringify(said)}`);
    if (mode === "readonly") {
      // Open SQLite handles can still save the layout and board after the
      // directory moves. New recovery files need the missing directory.
      expect(said).toContain(
        `This device's draft (comment/${encodeURIComponent(host)}).`,
      );
      expect(said).toContain("Copy it before leaving to keep it.");
    } else {
      expect(said).toContain(
        `Your comment on “Host of a draft typed just before a quit ${stamp}”.`,
      );
      expect(said).toContain(
        {
          offline: "The board did not take it: the board cannot be reached",
          lost: "The board had not answered its save.",
          newer:
            "It changed on another device. The board keeps the other device's text; yours was not written over it.",
        }[mode],
      );
    }
    expect(said).toContain("only on this device");
    expect(REFUSED).toContain(mode);
    return said;
  }
});
