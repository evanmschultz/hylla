import { randomUUID } from "node:crypto";
import {
  existsSync,
  mkdirSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { FakeMarkupDesktop } from "../../src/features/kanban/markup/desktopMarkup.test-support";
import { WebDriver } from "./webdriver";

/**
 * THE MARKUP COMMANDS ON THE REAL DESKTOP APP (DL-585 item 3), against what
 * the app's tests answer for them (`desktopMarkup.test-support.ts`): the copy
 * saved beside a card's file, the same copy for the same send, a numbered one
 * for another, a copy as Preview left it, the refusals, and the comment that
 * links it. Each call is made on the real desktop and on the fake, and the
 * answers must be the same.
 *
 * Preview itself is never launched here. Its opening takes the front from the
 * person at the screen (`open -a Preview`, no `-g`), and the page's call to it
 * cannot be answered in its place: the app's IPC `invoke` is not writable. So
 * only its refusal of a path outside the open folders is compared, which opens
 * nothing; the flow around it is the Playwright tier's (`board-markup.spec.ts`).
 *
 * Opt-in, as every test that opens a window is: it needs a desktop built with
 * the `wdio` feature, running in the background with its HOME set to a folder
 * this test may write in. Without that it reports SKIP.
 *
 *   HYLLA_REALAPP_WEBDRIVER  the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_HOME       a folder open in the app
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const HOME = process.env.HYLLA_REALAPP_HOME;
const declared = WEBDRIVER !== undefined && HOME !== undefined;

const PNG = new Uint8Array([
  0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x01, 0x02,
]);
const INKED = new Uint8Array([...PNG, 0x09, 0x09]);

type Said = { ok: unknown } | { err: unknown };

describe.skipIf(!declared)("the real desktop app's markup commands", () => {
  let wd: WebDriver;
  const made: string[] = [];

  /** What the fake answered, or rejected with, in the real command's shape. */
  function fakeSays(call: () => unknown): Said {
    try {
      return { ok: call() };
    } catch (err) {
      return { err };
    }
  }

  /**
   * A git project under the app's HOME with `shot.png` in its attachments
   * folder, on a new card the person made: the folder and the card's ids.
   */
  async function cardWithShot() {
    const dir = path.join(HOME as string, `markup-${randomUUID().slice(0, 8)}`);
    mkdirSync(path.join(dir, ".git"), { recursive: true });
    made.push(dir);
    const own = `${realpathSync(dir)}/.hylla/attachments`;
    mkdirSync(own, { recursive: true });
    writeFileSync(`${own}/shot.png`, PNG);
    const board = (await wd.invoke("hylla_kanban_board")) as {
      ok: { columns: { name: string }[]; recipients_default?: string[] };
    };
    const to = board.ok.recipients_default ?? [];
    const card = (await wd.invoke("hylla_card_create", {
      request: {
        key: randomUUID(),
        title: "Real app markup",
        body: "Made by markup.test.ts.",
        column: board.ok.columns[0].name,
        to,
        attachments: [`${own}/shot.png`],
      },
    })) as { ok?: { card_id: string }; err?: unknown };
    if (card.ok === undefined) {
      throw new Error(`no card: ${JSON.stringify(card.err)}`);
    }
    const cardId = card.ok.card_id;
    const read = (await wd.invoke("hylla_kanban_card", { cardId })) as {
      ok: { free_card: { attachments: { attachment_id: string }[] } };
    };
    const shotId = read.ok.free_card.attachments[0].attachment_id;
    return { own, cardId, shotId, to };
  }

  /** What Preview does when the person saves: the file replaced whole. */
  function saveInPreview(file: string, bytes: Uint8Array): void {
    const part = path.join(path.dirname(file), `.preview-${randomUUID()}`);
    writeFileSync(part, bytes);
    renameSync(part, file);
  }

  beforeAll(async () => {
    wd = await WebDriver.open(WEBDRIVER as string);
    await wd.until("the IPC bridge in the page", async () =>
      (await wd.run<boolean>(
        "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
      ))
        ? true
        : null,
    );
  }, 60_000);

  afterAll(async () => {
    await wd?.close();
    for (const dir of made) rmSync(dir, { recursive: true, force: true });
  });

  it("answer as the app's tests assume", async () => {
    const { own, cardId, shotId, to } = await cardWithShot();
    const fake = new FakeMarkupDesktop(
      own,
      [{ attachment_id: shotId, file_name: "shot.png", bytes: PNG }],
      realpathSync(HOME as string),
    );
    const same = async (
      real: Promise<Said>,
      assumed: () => unknown,
      what: string,
    ) => {
      const got = await real;
      expect(got, what).toEqual(fakeSays(assumed));
      return got;
    };
    const sendA = randomUUID();
    const sendB = randomUUID();

    const copy = (await same(
      wd.invoke("hylla_markup_copy", { attachmentId: shotId, send: sendA }),
      () => fake.copy(shotId, sendA),
      "a copy beside the file",
    )) as { ok: { path: string } };
    const at = copy.ok.path;
    expect(Array.from(readFileSync(at))).toEqual(Array.from(PNG));
    await same(
      wd.invoke("hylla_markup_copy", { attachmentId: shotId, send: sendA }),
      () => fake.copy(shotId, sendA),
      "the same send again: the same copy",
    );
    await same(
      wd.invoke("hylla_markup_copy", { attachmentId: shotId, send: sendB }),
      () => fake.copy(shotId, sendB),
      "another send: a numbered copy",
    );
    const gone = "hylla.work@main/attachment/not-here";
    await same(
      wd.invoke("hylla_markup_copy", { attachmentId: gone, send: sendA }),
      () => fake.copy(gone, sendA),
      "a file no longer on the board",
    );

    await same(
      wd.invoke("hylla_markup_copy_now", { path: at }),
      () => fake.copyNow(at),
      "the copy before Preview saved it",
    );
    saveInPreview(at, INKED);
    fake.saveInPreview(at, INKED);
    await same(
      wd.invoke("hylla_markup_copy_now", { path: at }),
      () => fake.copyNow(at),
      "the copy as Preview left it",
    );
    const missing = `${own}/never-saved.png`;
    await same(
      wd.invoke("hylla_markup_copy_now", { path: missing }),
      () => fake.copyNow(missing),
      "a copy that is not there",
    );
    // Refused before anything opens: no Preview is launched.
    const outside = path.join(tmpdir(), "outside-markup.png");
    for (const cmd of [
      "hylla_markup_copy_now",
      "hylla_markup_open_elsewhere",
    ]) {
      await same(
        wd.invoke(cmd, { path: outside }),
        () => fake.handle(cmd, { path: outside }),
        `${cmd} outside the open folders`,
      );
    }

    const request = {
      card_id: cardId,
      key: sendA,
      text: "Cut off here",
      to,
      markups: [
        { path: at, original: { kind: "attachment", attachment_id: shotId } },
      ],
    };
    // No board session runs beside this app, so its data folder has no
    // board-sessions folder: the app cannot read who holds the names the
    // comment goes to, stores it, and says so. The fake tells nothing.
    expect(
      await wd.invoke("hylla_card_comment", { request }),
      "the comment linking the copy",
    ).toEqual({
      ok: {
        ...(fake.comment(request) as Record<string, unknown>),
        not_held: {
          names: [],
          note: "Hylla could not check who holds these names now; the message is stored",
        },
      },
    });
    expect(existsSync(at)).toBe(true);
    const read = (await wd.invoke("hylla_kanban_card", { cardId })) as {
      ok: {
        free_card: {
          comments: {
            attachments: { path?: string; copy_of?: { file_name: string } }[];
          }[];
        };
      };
    };
    expect(
      read.ok.free_card.comments.at(-1)?.attachments.map((a) => a.copy_of),
    ).toEqual([{ file_name: "shot.png", attachment_id: shotId }]);
  }, 120_000);
});
