import {
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import type { Page, TestInfo } from "@playwright/test";
import { BACKEND, transitionsDone } from "./a11y-ipc";
import { AxeBuilder } from "./a11y-scan";
import { boardTile } from "./board-tile";
import { openPinnedBox } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import { expect, test } from "./strict-page";
import { installTauriShellBridge, KANBAN_ROUTES } from "./tauri-shell-bridge";
import { workWrite } from "./work-writes";

/**
 * A NEW FILE IS SAVED IN THE PROJECT'S ATTACHMENTS FOLDER, AND THE BOARD LINKS
 * TO IT (DL-473, DL-520). Against the LIVE devserver: each file the page adds
 * is written on disk by the backend, into `<git root>/.hylla/attachments/`,
 * and only its path, size and hash reach the board. The same component adds a
 * file to a comment, to a reply, and to the phone terminal's Compose box.
 *
 * Every case makes its own repository, card and question, so a retry starts
 * from nothing anyone touched. The clipboard is never read: a paste is an
 * event the page is handed, carrying a file the spec made.
 */

const ORCH = "e2e-orchestrator";
const HEADLINE = "Which layout?";
const WCAG = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];
const PNG = Buffer.from(
  "89504e470d0a1a0a0000000d4948445200000001000000010806000000" +
    "1f15c4890000000d49444154789c6360f8cfc0f01f0005000201e2b7e3" +
    "a10000000049454e44ae426082",
  "hex",
);

/**
 * The one folder the devserver treats as open (playwright.config.ts): a new
 * file is saved only inside it, as on the desktop only inside a folder the
 * person opened.
 */
function openDir(): string {
  const dir = process.env.HYLLA_E2E_OPEN_DIR;
  if (dir === undefined) {
    throw new Error(
      "HYLLA_E2E_OPEN_DIR is unset: playwright.config.ts declares the devserver's open folder",
    );
  }
  return realpathSync(dir);
}

/** A folder of this test's own inside the open one, removed after the test. */
function ownDir(info: TestInfo, what: string): string {
  const dir = path.join(
    openDir(),
    `${what}-${info.project.name}-${info.testId}-${info.retry}`,
  );
  mkdirSync(dir, { recursive: true });
  made.push(dir);
  return dir;
}

const made: string[] = [];
test.afterEach(() => {
  for (const dir of made.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
});

/** A git repository of this test's own, with a folder to work in. */
function repo(info: TestInfo): { root: string; work: string } {
  const root = path.join(ownDir(info, "repo"), "project");
  mkdirSync(path.join(root, ".git"), { recursive: true });
  mkdirSync(path.join(root, "src"), { recursive: true });
  return { root, work: path.join(root, "src") };
}

/** A card with one open question, made by the orchestrator. */
function mint(info: TestInfo, what: string): { nodeId: string; key: string } {
  const key = `e2e-newfile-${what}-${info.project.name}-${Date.now().toString(36)}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: ORCH,
    column: "backlog",
    title: `New file: ${what}`,
    body: "Minted by board-new-attachment.spec.ts.",
  }) as { node_id: string };
  workWrite("hylla_question_ask", {
    card_id: key,
    author: ORCH,
    title: HEADLINE,
    body: "Attach a picture of it.",
  });
  return { nodeId: card.node_id, key };
}

/** One pointer or click event the page saw, and what it landed on. */
interface PressEvent {
  type: string;
  /** The tag of its target, with its card id or test id when it has one. */
  target: string;
  /** Whether the target was in the page when the event came. */
  connected: boolean;
  detail: number;
}

/**
 * Records every pointerup, pointercancel and click, put there before the
 * app's own scripts run, so a run shows which of them the browser sent.
 */
async function recordPresses(page: Page): Promise<void> {
  await page.addInitScript(() => {
    const log: PressEvent[] = [];
    (window as unknown as { __presses: PressEvent[] }).__presses = log;
    const note = (e: Event) => {
      const t = e.target;
      const el = t instanceof Element ? t : null;
      const id =
        el?.closest<HTMLElement>("[data-board-card-id]")?.dataset.boardCardId ??
        el?.closest<HTMLElement>("[data-testid]")?.dataset.testid ??
        "";
      log.push({
        type: e.type,
        target: `${el?.tagName ?? String(t)}${id ? ` ${id}` : ""}`,
        connected: el?.isConnected ?? false,
        detail: e instanceof UIEvent ? e.detail : -1,
      });
    };
    for (const type of ["pointerup", "pointercancel", "click"])
      window.addEventListener(type, note, true);
  });
}

/** Whether tile `upper` is drawn before tile `lower` in their column. */
async function drawnAbove(
  page: Page,
  upper: string,
  lower: string,
): Promise<boolean> {
  return page.evaluate(
    ([u, l]) => {
      const tile = (id: string) =>
        document.querySelector(
          `section[data-column="backlog"] [data-board-card-id="${id}"]`,
        );
      const a = tile(u);
      const b = tile(l);
      if (a === null || b === null) return false;
      return (
        (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0
      );
    },
    [upper, lower],
  );
}

async function openCard(page: Page, nodeId: string, dir: string) {
  await page.goto(`/kanban.html?dir=${encodeURIComponent(dir)}`);
  const opener = await boardTile(page, nodeId);
  await expect(opener).toBeVisible({ timeout: 30_000 });
  await opener.click();
  const detail = page.getByTestId("kanban-card-detail");
  await expect(detail).toBeVisible();
  return detail;
}

/**
 * The pinned box as a comment: a card opens replying to its open question,
 * and "Comment instead" turns the same box to a comment.
 */
async function commentBox(detail: ReturnType<Page["getByTestId"]>) {
  // Folded as the card opens (DL-605 item 3): the person opens it.
  await openPinnedBox(detail);
  await detail.getByRole("button", { name: "Comment instead" }).click();
  const form = detail.getByTestId("kanban-comment-form");
  await expect(form).toBeVisible();
  return form;
}

async function picture(page: Page, info: TestInfo, name: string) {
  await transitionsDone(page);
  await page.screenshot({
    path: info.outputPath(`${name}-${info.project.name}.png`),
  });
}

test.describe("a new file (live devserver)", () => {
  test("added to a card with a comment, it is saved in the repository's folder and the comment links to it", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const { root, work } = repo(info);
    const card = mint(info, "card");
    const detail = await openCard(page, card.nodeId, work);
    // No file hangs on a card with no words: the card's "+" is its pinned
    // box's, beside Send, and says where files go with the button.
    await expect(
      detail.getByRole("region", { name: /^Linked files/ }),
    ).toHaveCount(0);
    // The card holds the agent's question, which is no comment: no
    // "Comments" heading while there are none.
    const comments = detail.getByRole("region", { name: /^Comments/ });
    await expect(comments).toHaveCount(0);
    const files = await commentBox(detail);
    await expect(files.getByTestId("add-files-place")).toHaveText(
      "Saves to project/.hylla/attachments",
    );
    const add = files.getByRole("button", { name: "Add file" });
    await expect(add).toBeVisible();
    // As easy to hit as Send beside it.
    const box = await add.boundingBox();
    expect(box?.height ?? 0).toBeGreaterThanOrEqual(32);

    await files.getByTestId("add-files-input").setInputFiles({
      name: "layout.png",
      mimeType: "image/png",
      buffer: PNG,
    });
    await expect(files.getByTestId("add-files-status")).toHaveText(
      "Added layout.png.",
    );
    const saved = path.join(root, ".hylla", "attachments", "layout.png");
    expect(readFileSync(saved).equals(PNG)).toBe(true);
    await expect(
      files.getByRole("list", { name: "Files sent with your comment" }),
    ).toContainText("layout.png");
    await files
      .getByRole("textbox", { name: "Comment" })
      .fill("This is the layout I mean.");
    // The agent's card names no one and its author holds no name now, so the
    // reply starts from the board's defaults, which the person may untick.
    await expect(files.getByTestId("composer-to-none")).toHaveCount(0);
    await expect(files.locator("[data-composer-to]")).toHaveAttribute(
      "data-recipients",
      JSON.stringify(["orch"]),
    );
    await picture(page, info, "comment-with-file-before-send");
    await files.getByRole("button", { name: "Send comment" }).click();
    await expect(detail.getByTestId("kanban-answer-status")).toHaveText(
      "Comment saved.",
    );
    // The board read again: the comment links to the file it saved.
    await expect(comments).toHaveAccessibleName("Comments (1)", {
      timeout: 15_000,
    });
    const entry = comments.locator("[data-entry-id]");
    await expect(entry).toContainText("This is the layout I mean.");
    const linked = entry.getByRole("button", {
      name: "Open linked file layout.png",
    });
    await expect(linked).toBeVisible();
    // A file the person added themselves is trusted (DL-534 item 1): its
    // picture is drawn from its own bytes, with no "trust this file?" first.
    await expect(linked.locator("img")).toHaveAttribute("src", /^blob:/);
    await expect(linked).not.toContainText("Not opened yet");
    // What it is, who added it, when, and where it was saved.
    const facts = entry
      .locator("[data-file-id]")
      .filter({
        has: page.getByRole("button", { name: "Open linked file layout.png" }),
      })
      .getByTestId("attachment-facts");
    await expect(facts).toContainText("PNG image");
    await expect(facts).toContainText(/Added by \S+ · \S/);
    await expect(facts).not.toContainText("time not recorded");
    await expect(facts).toContainText("Saved in project/.hylla/attachments");
    // Sent: the box is empty again, with no file waiting.
    await expect(files.getByRole("textbox", { name: "Comment" })).toHaveValue(
      "",
    );
    await expect(
      files.getByRole("list", { name: "Files sent with your comment" }),
    ).toHaveCount(0);
    await picture(page, info, "new-file-on-card");

    // Opening it asks nothing: this page has no viewer, and says only that.
    await linked.click();
    const open = page.getByTestId("card-file-open");
    await expect(open).toHaveAttribute("data-step", "nowhere");
    await expect(page.getByTestId("file-trust-prompt")).toHaveCount(0);
    await open.getByRole("button", { name: "Close" }).click();

    const axe = await new AxeBuilder({ page })
      .include('[data-testid="kanban-card-detail"]')
      .withTags(WCAG)
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    // Nothing is held back, so the page reports no error at all.
    expect(errors, errors.join("\n")).toEqual([]);
  });

  test("the person makes a card with a file, and the card is made with it", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const { root, work } = repo(info);
    const title = `Made by the person ${info.project.name} ${Date.now().toString(36)}`;
    await page.goto(`/kanban.html?dir=${encodeURIComponent(work)}`);
    await page.getByTestId("kanban-new-card-open").click();
    const panel = page.getByTestId("kanban-new-card");
    await expect(panel).toBeVisible();
    // The board gives its place to the new card, as to an open card.
    await expect(page.getByTestId("kanban-board")).toBeHidden();
    const form = panel.getByTestId("kanban-new-card-form");
    await form.getByRole("textbox", { name: "Title" }).fill(title);
    await form
      .getByRole("textbox", { name: "Details" })
      .fill("Made in the **app**, with a picture.");
    await expect(form.getByTestId("add-files-place")).toHaveText(
      "Saves to project/.hylla/attachments",
    );
    await form.getByTestId("add-files-input").setInputFiles({
      name: "made.png",
      mimeType: "image/png",
      buffer: PNG,
    });
    await expect(
      form.getByRole("list", { name: "Files the card is made with" }),
    ).toContainText("made.png");
    await picture(page, info, "new-card-before-create");
    const axe = await new AxeBuilder({ page })
      .include('[data-testid="kanban-new-card"]')
      .withTags(WCAG)
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);

    await form.getByRole("button", { name: "Create card" }).click();
    await expect(page.getByTestId("kanban-notice")).toHaveText(
      `Created “${title}”.`,
    );
    await expect(panel).toHaveCount(0);
    const saved = path.join(root, ".hylla", "attachments", "made.png");
    expect(readFileSync(saved).equals(PNG)).toBe(true);

    // On the board, as the orchestrator reads it: the person's card, in the
    // first column, with the file it was made with.
    let madeId = "";
    let madeColumn = "";
    await expect
      .poll(
        () => {
          const board = workWrite("hylla_board_get", {}) as {
            cards: {
              node_id: string;
              title: string;
              body: string;
              column: string;
              attachments?: { path: string }[];
            }[];
          };
          const made = board.cards.find((c) => c.title === title);
          if (made === undefined) return null;
          madeId = made.node_id;
          madeColumn = made.column;
          return {
            body: made.body,
            files: made.attachments?.map((a) => a.path),
          };
        },
        { timeout: 15_000 },
      )
      .toEqual({
        body: "Made in the **app**, with a picture.",
        files: [saved],
      });
    // By its own id in its own column: the first column holds every card the
    // suite makes, hundreds by the end of a run, and words alone match
    // inside any of them.
    const opener = await boardTile(page, madeId, {
      column: madeColumn,
      firstRead: 15_000,
    });
    await expect(opener).toBeVisible({ timeout: 15_000 });
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    // A press that opened nothing fails here, by name, not as a timeout on
    // what the card holds.
    await expect(detail).toBeVisible();
    const files = detail.getByRole("region", { name: "Linked files (1)" });
    // It opens on its Details; its file is one press away (DL-613).
    await files.getByRole("button", { name: "Show linked files" }).click();
    const linked = files.getByRole("button", {
      name: "Open linked file made.png",
    });
    await expect(linked.locator("img")).toHaveAttribute("src", /^blob:/);
    await picture(page, info, "new-card-made");
    expect(errors, errors.join("\n")).toEqual([]);
  });

  // Gate run: cards from other workers came in above the pressed tile during
  // the press, and the press opened nothing.
  test("a card drawn above a tile while it is pressed leaves the press opening that tile", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const { work } = repo(info);
    const stamp = `${info.project.name}-${Date.now().toString(36)}`;
    const pressed = mint(info, `pressed-${stamp}`);
    await page.goto(`/kanban.html?dir=${encodeURIComponent(work)}`);
    const tile = await boardTile(page, pressed.nodeId, { column: "backlog" });
    await tile.scrollIntoViewIfNeeded();
    const box = await tile.boundingBox();
    if (box === null) throw new Error("the pressed tile has no box");
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    // Newest first: the card made now is drawn above the pressed one, and
    // the pressed tile moves out from under the pointer.
    const above = mint(info, `above-${stamp}`);
    await expect(
      page.locator(
        `section[data-column="backlog"] [data-board-card-id="${above.nodeId}"]`,
      ),
    ).toBeVisible({ timeout: 15_000 });
    // The case's own premise, named when it does not hold: a column kept in
    // place by scroll anchoring leaves the tile under the pointer.
    await expect
      .poll(async () => (await tile.boundingBox())?.y ?? box.y, {
        message: "the pressed tile did not move from under the pointer",
      })
      .toBeGreaterThanOrEqual(box.y + box.height);
    await page.mouse.up();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    await expect(
      detail.getByRole("heading", {
        name: `New file: pressed-${stamp}`,
        exact: true,
      }),
    ).toBeVisible();
    expect(errors, errors.join("\n")).toEqual([]);
  });

  // Gate run, WebKit: a board read during the press topped a card from below
  // the pressed one; the pressed tile's node was moved to redraw the order,
  // WebKit sent no click for that press, and nothing opened.
  test("a card topped above a tile while it is pressed leaves the press opening that tile", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const { work } = repo(info);
    const stamp = `${info.project.name}-${Date.now().toString(36)}`;
    // Newest first: the pressed card, made last, is drawn above the other.
    const topped = mint(info, `topped-${stamp}`);
    const pressed = mint(info, `pressed-${stamp}`);
    await recordPresses(page);
    await page.goto(`/kanban.html?dir=${encodeURIComponent(work)}`);
    const tile = await boardTile(page, pressed.nodeId, { column: "backlog" });
    await tile.scrollIntoViewIfNeeded();
    await expect(
      page.locator(
        `section[data-column="backlog"] [data-board-card-id="${topped.nodeId}"]`,
      ),
    ).toBeAttached();
    expect(
      await drawnAbove(page, pressed.nodeId, topped.nodeId),
      "the pressed card is drawn above the other before the press",
    ).toBe(true);
    const box = await tile.boundingBox();
    if (box === null) throw new Error("the pressed tile has no box");
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    // An escalation puts its card back on top of its column, over the
    // pressed one, so the board moves the pressed tile's node.
    workWrite("hylla_card_comment", {
      card_key: topped.key,
      author: ORCH,
      body: "Topped by board-new-attachment.spec.ts.",
      escalate: true,
    });
    await expect
      .poll(() => drawnAbove(page, topped.nodeId, pressed.nodeId), {
        message: "the topped card was not drawn above the pressed one",
        timeout: 15_000,
      })
      .toBe(true);
    await page.mouse.up();
    const detail = page.getByTestId("kanban-card-detail");
    try {
      await expect(detail).toBeVisible();
      await expect(
        detail.getByRole("heading", {
          name: `New file: pressed-${stamp}`,
          exact: true,
        }),
      ).toBeVisible();
    } finally {
      const presses = await page.evaluate(
        () => (window as unknown as { __presses: PressEvent[] }).__presses,
      );
      await info.attach("press-events", {
        body: JSON.stringify(presses, null, 2),
        contentType: "application/json",
      });
    }
    expect(errors, errors.join("\n")).toEqual([]);
  });

  test("pasted into a reply, it is sent with the reply", async ({
    page,
  }, info) => {
    const errors = collectBrowserErrors(page);
    const { root, work } = repo(info);
    const card = mint(info, "answer");
    const detail = await openCard(page, card.nodeId, work);
    await openPinnedBox(detail);
    const form = detail.getByTestId("kanban-answer-form");
    const box = form.getByRole("textbox", {
      name: `Your reply to: ${HEADLINE}`,
    });
    await box.fill("This one.");
    await expect(form.getByTestId("add-files-place")).toHaveText(
      "Saves to project/.hylla/attachments",
    );
    // A paste the page is handed, holding a file this spec made.
    await box.evaluate((el, bytes) => {
      const file = new File([new Uint8Array(bytes)], "image.png", {
        type: "image/png",
      });
      const paste = new Event("paste", { bubbles: true, cancelable: true });
      Object.defineProperty(paste, "clipboardData", {
        value: { files: [file], types: ["Files"] },
      });
      el.dispatchEvent(paste);
    }, Array.from(PNG));
    const sent = form.getByRole("list", {
      name: "Files sent with your reply",
    });
    await expect(sent.getByRole("listitem")).toHaveCount(1);
    await expect(sent).toContainText(/Pasted .*\.png/);
    // The typed text is the box's own; the paste added none.
    await expect(box).toHaveValue("This one.");
    await picture(page, info, "new-file-on-answer");

    await form.getByRole("button", { name: "Send reply" }).click();
    await expect(detail.getByTestId("kanban-answer-status")).toHaveText(
      "Reply saved.",
    );
    // The one file in the folder is the pasted one, byte for byte.
    const folder = path.join(root, ".hylla", "attachments");
    const names = readdirSync(folder);
    expect(names).toEqual([expect.stringMatching(/^Pasted .*\.png$/)]);
    expect(readFileSync(path.join(folder, names[0])).equals(PNG)).toBe(true);
    // The answer, as the orchestrator reads the board, links to that file.
    await expect
      .poll(
        () => {
          const board = workWrite("hylla_board_get", {
            include_archived: true,
            include_threads: true,
          }) as {
            cards: {
              node_id: string;
              questions: {
                answers: { attachments?: { path: string }[] }[];
              }[];
            }[];
          };
          const read = board.cards.find((c) => c.node_id === card.nodeId);
          return read?.questions[0]?.answers[0]?.attachments?.map(
            (a) => a.path,
          );
        },
        { timeout: 15_000 },
      )
      .toEqual([path.join(folder, names[0])]);
    // The person sent the file, so it is trusted (DL-534 item 1): the answer
    // draws its picture, and nothing is held back.
    const shown = detail.getByRole("button", {
      name: /^Open linked file Pasted /,
    });
    await expect(shown.locator("img")).toHaveAttribute("src", /^blob:/, {
      timeout: 15_000,
    });
    expect(errors, errors.join("\n")).toEqual([]);
  });

  test("a name that would hide the file is refused in words, and nothing is saved", async ({
    page,
    browserErrors,
  }, info) => {
    // The devserver's refusal of the name, which the test provokes.
    browserErrors.expect(/status of 400 \(Bad Request\)$/);
    const { root, work } = repo(info);
    const card = mint(info, "refused");
    const detail = await openCard(page, card.nodeId, work);
    const files = await commentBox(detail);
    await expect(files.getByTestId("add-files-place")).toHaveText(/Saves to/);
    await files.getByTestId("add-files-input").setInputFiles({
      name: ".hidden",
      mimeType: "text/plain",
      buffer: Buffer.from("x"),
    });
    const alert = files.getByRole("alert");
    await expect(alert).toBeVisible();
    await expect(alert).toHaveAttribute("data-tone", "error");
    await expect(alert).toContainText(
      'Hylla cannot save a file named ".hidden": a name starting with a dot hides the file.',
    );
    expect(() =>
      readFileSync(path.join(root, ".hylla", "attachments", ".hidden")),
    ).toThrow();
    await picture(page, info, "new-file-refused");
  });

  test("outside the folders open in Hylla, the place is refused in words and nothing is saved", async ({
    page,
    browserErrors,
  }, info) => {
    // The devserver's refusal of the place, which the test provokes.
    browserErrors.expect(/status of 403 \(Forbidden\)$/);
    // A repository, so only the open-folder rule can refuse it.
    const closed = mkdtempSync(path.join(tmpdir(), "hylla-e2e-closed-"));
    try {
      mkdirSync(path.join(closed, ".git"));
      const card = mint(info, "closed");
      const detail = await openCard(page, card.nodeId, closed);
      const files = await commentBox(detail);
      await expect(files.getByTestId("add-files-place")).toHaveText(
        "That folder is outside the folders open in Hylla.",
      );
      await files.getByTestId("add-files-input").setInputFiles({
        name: "photo.png",
        mimeType: "image/png",
        buffer: PNG,
      });
      const alert = files.getByRole("alert");
      await expect(alert).toHaveAttribute("data-tone", "error");
      await expect(alert).toContainText(
        "That folder is outside the folders open in Hylla.",
      );
      await picture(page, info, "new-file-outside-open-folders");
      expect(readdirSync(closed)).toEqual([".git"]);
      await expect(
        files.getByRole("list", { name: "Files sent with your comment" }),
      ).toHaveCount(0);
    } finally {
      rmSync(closed, { recursive: true, force: true });
    }
  });

  test("outside any repository, nothing is saved until a folder is chosen", async ({
    page,
    browserErrors,
  }, info) => {
    // The devserver's "choose a folder first", which the test provokes.
    browserErrors.expect(/status of 409 \(Conflict\)$/);
    const plain = ownDir(info, "norepo");
    const card = mint(info, "norepo");
    const detail = await openCard(page, card.nodeId, plain);
    const files = await commentBox(detail);
    await expect(files.getByTestId("add-files-place")).toHaveText(
      "Not in a git repository. You choose where files go.",
    );
    const input = files.getByTestId("add-files-input");
    const photo = { name: "photo.png", mimeType: "image/png", buffer: PNG };
    await input.setInputFiles(photo);
    const picker = page.getByTestId("attachment-folder-picker");
    await expect(picker).toBeVisible();
    await expect(
      picker.getByRole("heading", { name: "Where files go" }),
    ).toBeVisible();
    await picture(page, info, "new-file-choose-folder");
    // Nothing was saved while the question was open.
    expect(readdirSync(plain, { recursive: true })).toEqual([]);
    await picker.getByRole("button", { name: "Cancel" }).click();
    await expect(files.getByRole("alert")).toContainText(
      "Not added: photo.png. Hylla saves nothing until you choose a folder.",
    );
    expect(readdirSync(plain, { recursive: true })).toEqual([]);

    // Chosen: the picker opens at the project's attachments folder inside its
    // .hylla folder, never the project's root; the waiting file is saved
    // there, and the choice is kept.
    await input.setInputFiles(photo);
    await expect(picker).toBeVisible();
    const name = path.basename(plain);
    await expect(picker.getByTestId("attachment-folder-chosen")).toHaveText(
      `Files will go to ${name}/.hylla/attachments`,
    );
    await picker.getByRole("button", { name: "Use this folder" }).click();
    await expect(picker).toBeHidden();
    await expect(files.getByTestId("add-files-status")).toHaveText(
      "Added photo.png.",
    );
    expect(
      readFileSync(path.join(plain, ".hylla/attachments/photo.png")).equals(
        PNG,
      ),
    ).toBe(true);
    // Nothing loose at the project's root.
    expect(readdirSync(plain)).toEqual([".hylla"]);
    // openCard's goto is the fresh load: a reload first would be cut off by
    // it mid-load, and its cancelled recovery read is a page error.
    const again = await openCard(page, card.nodeId, plain);
    await expect(
      (await commentBox(again)).getByTestId("add-files-place"),
    ).toHaveText(`Saves to ${name}/.hylla/attachments`);
  });
});

test.describe("the phone terminal bar's + (live devserver)", () => {
  /** The phone terminal's bar for a folder in `work`, with no shell behind it. */
  async function mountBar(page: Page, work: string) {
    await installTauriShellBridge(page, BACKEND, KANBAN_ROUTES);
    await page.goto("/kanban.html", { waitUntil: "load" });
    await page.addScriptTag({
      type: "module",
      content: `import { mountCompose } from "/tests/e2e/mount/compose.tsx"; mountCompose(${JSON.stringify({ cwd: work })});`,
    });
    const keys = page.getByRole("toolbar", { name: "Terminal keys" });
    await expect(keys).toBeVisible({ timeout: 30_000 });
    await expect(page.getByTestId("add-files-place")).toHaveText(
      "Saves to project/.hylla/attachments",
    );
    return keys;
  }

  test("sits at the far left of the bar, and with Compose open the file's desktop path is written into Compose", async ({
    page,
  }, info) => {
    test.skip(
      /1280x800/.test(info.project.name),
      "The bar is the phone's; it is judged at the phone and tablet sizes",
    );
    const { root, work } = repo(info);
    const keys = await mountBar(page, work);
    const plus = keys.getByRole("button", { name: "Add file" });
    await expect(keys.getByRole("button").first()).toHaveAccessibleName(
      "Add file",
    );
    // Left of every other key on the bar, and a finger's size.
    const plusBox = await plus.boundingBox();
    const composeBox = await keys
      .getByRole("button", { name: "Compose" })
      .boundingBox();
    expect(plusBox?.x ?? Number.POSITIVE_INFINITY).toBeLessThan(
      composeBox?.x ?? 0,
    );
    expect(plusBox?.height ?? 0).toBeGreaterThanOrEqual(44);
    await keys.getByRole("button", { name: "Compose" }).click();
    const box = page.getByRole("textbox", { name: "Compose" });
    await box.fill("Look at ");
    // One "+" on screen with Compose open: the bar's.
    await expect(page.getByRole("button", { name: "Add file" })).toHaveCount(1);
    await page.getByTestId("add-files-input").setInputFiles({
      name: "screen shot.png",
      mimeType: "image/png",
      buffer: PNG,
    });
    const saved = path.join(root, ".hylla", "attachments", "screen shot.png");
    await expect(box).toHaveValue(`Look at ${saved.replace(/ /g, "\\ ")} `);
    expect(readFileSync(saved).equals(PNG)).toBe(true);
    await picture(page, info, "compose-attachment");
    const axe = await new AxeBuilder({ page })
      .include('[data-testid="add-files"]')
      .withTags(WCAG)
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
  });

  test("with Compose closed and no shell to type into, the file is saved and the bar says it was not typed", async ({
    page,
  }, info) => {
    test.skip(
      /1280x800/.test(info.project.name),
      "The bar is the phone's; it is judged at the phone and tablet sizes",
    );
    const { root, work } = repo(info);
    const keys = await mountBar(page, work);
    await page.getByTestId("add-files-input").setInputFiles({
      name: "shot.png",
      mimeType: "image/png",
      buffer: PNG,
    });
    const saved = path.join(root, ".hylla", "attachments", "shot.png");
    const alert = page.getByRole("alert");
    await expect(alert).toHaveAttribute("data-tone", "error");
    await expect(alert).toContainText("Not inserted");
    await expect(alert).toContainText("Saved. No shell to type it into.");
    // Where it was saved, behind "More": the one fold arrow (DL-546 item 1).
    const where = alert.getByText(`Saved to ${saved}`);
    await expect(where).toBeHidden();
    await alert.getByRole("button", { name: "Show more" }).click();
    await expect(where).toBeVisible();
    expect(readFileSync(saved).equals(PNG)).toBe(true);
    // Drawn above the bar, not squeezed into it: the bar's keys keep their
    // place and the whole notice is on screen.
    const bar = await keys.boundingBox();
    const notice = await alert.boundingBox();
    const viewport = page.viewportSize();
    expect((notice?.y ?? 0) + (notice?.height ?? 0)).toBeLessThanOrEqual(
      (bar?.y ?? 0) + 1,
    );
    expect(notice?.x ?? -1).toBeGreaterThanOrEqual(0);
    expect((notice?.x ?? 0) + (notice?.width ?? 0)).toBeLessThanOrEqual(
      viewport?.width ?? 0,
    );
    await picture(page, info, "bar-plus-not-inserted");
    const axe = await new AxeBuilder({ page })
      .include('[data-testid="add-files"]')
      .withTags(WCAG)
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await alert.getByRole("button", { name: "Dismiss" }).click();
    await expect(alert).toBeHidden();
  });
});
