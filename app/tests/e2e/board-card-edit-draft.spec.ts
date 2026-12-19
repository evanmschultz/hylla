import type { Locator, Page, Response, TestInfo } from "@playwright/test";
import { BACKEND_URL } from "./backend";
import { ownStamp } from "./board-own-column";
import { boardTile } from "./board-tile";
import { openCardHeader } from "./card-box";
import { picture } from "./picture";
import { expect, test } from "./strict-page";

/**
 * WHAT THE PERSON TYPES INTO A CARD'S TITLE AND TEXT IS KEPT ON THE DEVICE
 * UNTIL IT IS SAVED OR THROWN AWAY (`CardEditText.tsx`, `cardEditDraft.ts`).
 * Against the live devserver and its recovery store, which this context
 * holds on its own (`recovery-session.ts`), so the words outlive a reload as
 * they outlive a relaunch of the app.
 *
 * Only who made a card may change its words, so each case makes its own card
 * as the person, through the devserver's own route, in a column of its own,
 * and removes both at its end. A change "on the other device" is the same
 * route, called from the test, not the page: the person's own edit from
 * elsewhere, since no agent may change a card the person made.
 *
 * A reload ends the page, and a write the store has not answered yet goes
 * with it. So before each reload the case waits for the store's answer to the
 * write or delete it is about to depend on.
 */

const KANBAN_URL = "/kanban.html";
const KEPT_LINE = "Your unsaved changes from before are shown.";
const CHANGED_LINE =
  "This card changed since you typed this. Saving puts your text in place of the new one.";
const KEPT_ON_DEVICE = "They are kept on this device.";
const SAVED_LINE = "Saved the title and text.";

/** A card this case made as the person, and the column it alone uses. */
interface Made {
  id: string;
  column: string;
  title: string;
  body: string;
}

/** The card as the board holds it now. */
interface Stored {
  version: string;
  title: string;
  body: string;
  comments: { id: string }[];
  links?: { key: string }[];
}

async function post(
  page: Page,
  route: string,
  data: unknown,
): Promise<unknown> {
  const res = await page.request.post(`${BACKEND_URL}${route}`, { data });
  expect(res.ok(), `POST ${route}: ${res.status()} ${await res.text()}`).toBe(
    true,
  );
  return res.json();
}

async function readCard(page: Page, id: string): Promise<Stored> {
  const res = await page.request.get(
    `${BACKEND_URL}/kanban_card?id=${encodeURIComponent(id)}`,
  );
  expect(res.ok(), `GET /kanban_card: ${res.status()}`).toBe(true);
  const read = (await res.json()) as { free_card: Stored | null };
  if (read.free_card === null)
    throw new Error(`card ${id} is not on the board`);
  return read.free_card;
}

/** A card the person made, in a column only this case uses. */
async function makeCard(
  page: Page,
  info: TestInfo,
  what: string,
): Promise<Made> {
  const stamp = ownStamp(info).toLowerCase();
  const column = `e2e-edit-${stamp}`;
  await post(page, "/board_column", { op: "add", name: column });
  const title = `Edit draft ${what} ${stamp}`;
  const body = "The words the card was made with.";
  const made = (await post(page, "/card_create", {
    key: `e2e-edit-draft-${what}-${stamp}`,
    title,
    body,
    column,
    to: ["orchestrator"],
  })) as { node_id: string };
  return { id: made.node_id, column, title, body };
}

/** The card goes, then its column: a column holding a card cannot. */
async function removeCard(page: Page, made: Made): Promise<void> {
  const now = await readCard(page, made.id);
  await post(page, "/card_delete", {
    card_id: made.id,
    card_version: now.version,
    thread: now.comments.map((c) => c.id),
  });
  await post(page, "/board_column", { op: "remove", name: made.column });
}

/** The page's one load of its recovery store, which every page starts. */
function storeLoaded(page: Page): Promise<Response> {
  return page.waitForResponse(
    (r) =>
      new URL(r.url()).pathname === "/recovery" &&
      r.request().method() === "GET" &&
      r.ok(),
  );
}

/** The store's box for one card's edit (`fieldPlace` in `fieldDraft.ts`). */
function boxOf(cardId: string): string {
  return `card-edit/${encodeURIComponent(cardId)}`;
}

/** The store's answer that it wrote this title and text for the card. */
function keptWrite(
  page: Page,
  cardId: string,
  title: string,
  body: string,
): Promise<Response> {
  const box = boxOf(cardId);
  return page.waitForResponse(async (r) => {
    if (new URL(r.url()).pathname !== "/recovery_write") return false;
    const sent = r.request().postDataJSON() as {
      record?: { key?: string; body?: Record<string, string> };
    } | null;
    const record = sent?.record;
    if (
      record?.key !== box ||
      record.body?.title !== title ||
      record.body?.body !== body
    )
      return false;
    if (!r.ok()) return false;
    return ((await r.json()) as { kind?: string }).kind === "written";
  });
}

/** The store's answer to the delete of the card's box. */
function keptDelete(page: Page, cardId: string): Promise<Response> {
  const box = boxOf(cardId);
  return page.waitForResponse(
    (r) =>
      new URL(r.url()).pathname === "/recovery_delete" &&
      (r.request().postDataJSON() as { key?: string } | null)?.key === box &&
      r.ok(),
  );
}

/** Opens the board and waits until its recovery store has loaded. */
async function openBoard(page: Page): Promise<void> {
  const loaded = storeLoaded(page);
  await page.goto(KANBAN_URL);
  await loaded;
}

/** Reloads the page, as the app is after a relaunch, and waits for the store. */
async function reload(page: Page): Promise<void> {
  const loaded = storeLoaded(page);
  await page.reload();
  await loaded;
}

/**
 * Opens the card's editor as the person does: the card, if it is not open,
 * then its header, then "Edit title and text".
 */
async function openEditor(page: Page, made: Made): Promise<Locator> {
  const detail = page.getByTestId("kanban-card-detail");
  if (!(await detail.isVisible()))
    await (await boardTile(page, made.id, { column: made.column })).click();
  await expect(detail, "the card is open").toBeVisible();
  await openCardHeader(detail);
  await detail.getByRole("button", { name: "Edit title and text" }).click();
  const dialog = page.getByRole("dialog", { name: "Title and text" });
  await expect(dialog, "the editor is open").toBeVisible();
  return dialog;
}

function boxes(dialog: Locator): { title: Locator; text: Locator } {
  return {
    title: dialog.getByLabel("Title", { exact: true }),
    text: dialog.getByLabel("Text", { exact: true }),
  };
}

test.describe("the card editor keeps what is typed (live devserver)", () => {
  test("a reload keeps what was typed, until Discard them throws it away", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const made = await makeCard(page, info, "reload");
    const typedTitle = `${made.title} retitled`;
    const typedText = "New words typed on this device and not saved.";
    await openBoard(page);
    let dialog = await openEditor(page, made);
    let { title, text } = boxes(dialog);

    const written = keptWrite(page, made.id, typedTitle, typedText);
    await title.fill(typedTitle);
    await text.fill(typedText);
    await written;

    await reload(page);
    dialog = await openEditor(page, made);
    ({ title, text } = boxes(dialog));
    await expect(title, "the typed title is back after the reload").toHaveValue(
      typedTitle,
    );
    await expect(text, "the typed text is back after the reload").toHaveValue(
      typedText,
    );
    await expect(
      dialog.getByText(KEPT_LINE),
      "the editor says it shows unsaved changes",
    ).toBeVisible();
    await picture(page, info, "card-edit-kept-line");

    const deleted = keptDelete(page, made.id);
    await dialog.getByRole("button", { name: "Discard them" }).click();
    await expect(title, "Discard them puts the card's title back").toHaveValue(
      made.title,
    );
    await expect(text, "Discard them puts the card's text back").toHaveValue(
      made.body,
    );
    await expect(
      dialog.getByText(KEPT_LINE),
      "nothing kept is shown after Discard them",
    ).toHaveCount(0);
    await deleted;

    await reload(page);
    dialog = await openEditor(page, made);
    ({ title, text } = boxes(dialog));
    await expect(title, "after a reload the card's title shows").toHaveValue(
      made.title,
    );
    await expect(text, "after a reload the card's text shows").toHaveValue(
      made.body,
    );
    await expect(
      dialog.getByText(KEPT_LINE),
      "nothing kept comes back after a reload",
    ).toHaveCount(0);
    await removeCard(page, made);
  });

  test("Escape and a press outside keep what was typed; Cancel throws it away", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const made = await makeCard(page, info, "close");
    const first = "Words typed before Escape.";
    const more = "Words typed before Escape, and more before a press outside.";
    await openBoard(page);
    let dialog = await openEditor(page, made);
    await boxes(dialog).text.fill(first);

    await page.keyboard.press("Escape");
    await expect(dialog, "Escape closes the editor").toBeHidden();
    dialog = await openEditor(page, made);
    await expect(
      boxes(dialog).text,
      "the text typed before Escape is shown again",
    ).toHaveValue(first);
    await expect(
      dialog.getByText(KEPT_LINE),
      "the editor says it shows unsaved changes",
    ).toBeVisible();

    await boxes(dialog).text.fill(more);
    // A press on the scrim just above the dialog, away from every control.
    // The dialog closes as the press goes down, so the release lands on the
    // card behind it and presses nothing there.
    const at = await dialog.boundingBox();
    if (at === null) throw new Error("the editor has no box on screen");
    const x = at.x + at.width / 2;
    const y = at.y - 8;
    expect(
      await page.evaluate(
        ([px, py]) =>
          document.elementFromPoint(px, py)?.getAttribute("data-slot") ?? null,
        [x, y],
      ),
      "the press lands on the scrim, outside the dialog",
    ).toBe("dialog-overlay");
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.up();
    await expect(dialog, "a press outside closes the editor").toBeHidden();
    dialog = await openEditor(page, made);
    await expect(
      boxes(dialog).text,
      "the text typed before the press outside is shown again",
    ).toHaveValue(more);

    await dialog.getByRole("button", { name: "Cancel" }).click();
    await expect(dialog, "Cancel closes the editor").toBeHidden();
    dialog = await openEditor(page, made);
    await expect(
      boxes(dialog).title,
      "after Cancel the card's title shows",
    ).toHaveValue(made.title);
    await expect(
      boxes(dialog).text,
      "after Cancel the card's text shows",
    ).toHaveValue(made.body);
    await expect(
      dialog.getByText(KEPT_LINE),
      "nothing kept is shown after Cancel",
    ).toHaveCount(0);
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await removeCard(page, made);
  });

  test("a save over a card changed elsewhere is refused and kept, and goes over it once told", async ({
    page,
    browserErrors,
  }, info) => {
    test.setTimeout(120_000);
    // The refused save is answered 409, and the browser logs that answer.
    browserErrors.expect(/status of 409 \(Conflict\)$/);
    const made = await makeCard(page, info, "stale");
    const typed = "The text typed here, over a card that changed meanwhile.";
    const other = "The text written on the other device meanwhile.";
    await openBoard(page);
    const dialog = await openEditor(page, made);
    const { text } = boxes(dialog);
    const written = keptWrite(page, made.id, made.title, typed);
    await text.fill(typed);
    await written;

    // The other device: the person's own edit, through the devserver.
    const before = await readCard(page, made.id);
    await post(page, "/card_edit", {
      card_id: made.id,
      card_version: before.version,
      body: other,
    });
    // The page reads the newer card on its poll. Only a card the page has
    // read can be named in the notice, so the save waits for it.
    const detail = page.getByTestId("kanban-card-detail");
    await expect(
      detail.getByTestId("kanban-card-details"),
      "the open card shows the text from the other device",
    ).toContainText(other, { timeout: 15_000 });
    await expect(text, "the typed text stays in the box").toHaveValue(typed);
    await expect(
      dialog.getByText(CHANGED_LINE),
      "no notice before a save is tried",
    ).toHaveCount(0);

    await dialog.getByRole("button", { name: "Save" }).click();
    const alert = dialog.getByRole("alert");
    await expect(
      alert,
      "the refusal says the card changed elsewhere",
    ).toContainText("This card changed elsewhere");
    await expect(
      alert,
      "the refusal says the words are kept on this device",
    ).toContainText(KEPT_ON_DEVICE);
    await expect(dialog, "the editor stays open").toBeVisible();
    await expect(text, "the typed text is still in the box").toHaveValue(typed);
    await picture(page, info, "card-edit-stale-refusal");

    await expect(
      dialog.getByText(CHANGED_LINE),
      "the editor says a save puts the text over the newer card",
    ).toBeVisible();
    await dialog.getByText("Show the card now", { exact: true }).click();
    await expect(
      dialog.locator("details"),
      "Show the card now opens",
    ).toHaveAttribute("open", "");
    await expect(
      dialog.getByText(other, { exact: true }),
      "the card's newer text shows in the editor",
    ).toBeVisible();
    await picture(page, info, "card-edit-changed-notice");

    await dialog.getByRole("button", { name: "Save" }).click();
    await expect(dialog, "the second save closes the editor").toBeHidden();
    await expect(
      detail.getByTestId("kanban-answer-status"),
      "the card says it saved",
    ).toContainText(SAVED_LINE);
    await expect(
      detail.getByTestId("kanban-card-details"),
      "the card shows the typed text",
    ).toContainText(typed, { timeout: 15_000 });
    const stored = await readCard(page, made.id);
    expect(stored.body, "the board holds the typed text").toBe(typed);
    expect(
      stored.title,
      "the title is the card's own: the save sent only the text",
    ).toBe(made.title);
    await removeCard(page, made);
  });

  test("a keyboard save names each removed link in the card status", async ({
    page,
  }, info) => {
    const made = await makeCard(page, info, "links");
    const original = await readCard(page, made.id);
    await post(page, "/card_edit", {
      card_id: made.id,
      card_version: original.version,
      body: "[Plan](./ref/plan) [Notes](./ref/notes)",
      links: ["plan", "notes"].map((key) => ({
        key,
        target: { kind: "person", name: "developer" },
      })),
    });
    await openBoard(page);
    const dialog = await openEditor(page, made);
    await boxes(dialog).text.fill("Plain text");
    await dialog.getByRole("button", { name: "Save" }).press("Enter");
    await expect(dialog).toBeHidden();
    const status = page.getByTestId("kanban-answer-status");
    await expect(status).toHaveRole("status");
    await expect(status).toContainText("Removed links: plan, notes.");
    await expect(status).toBeVisible();
    await page
      .getByRole("button", { name: "Change who gets this card" })
      .press("Tab");
    await expect(status).toBeFocused();
    expect((await readCard(page, made.id)).links ?? []).toEqual([]);
    await removeCard(page, made);
  });

  test("saved words are not kept: after a reload the editor shows the card", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const made = await makeCard(page, info, "saved");
    const typedTitle = `${made.title} saved`;
    const typedText = "New words, saved.";
    await openBoard(page);
    let dialog = await openEditor(page, made);
    const written = keptWrite(page, made.id, typedTitle, typedText);
    await boxes(dialog).title.fill(typedTitle);
    await boxes(dialog).text.fill(typedText);
    await written;

    const deleted = keptDelete(page, made.id);
    await dialog.getByRole("button", { name: "Save" }).click();
    await expect(dialog, "the save closes the editor").toBeHidden();
    await deleted;
    const stored = await readCard(page, made.id);
    expect(stored.title, "the board holds the typed title").toBe(typedTitle);
    expect(stored.body, "the board holds the typed text").toBe(typedText);

    await reload(page);
    dialog = await openEditor(page, made);
    await expect(
      boxes(dialog).title,
      "after a reload the saved title shows",
    ).toHaveValue(typedTitle);
    await expect(
      boxes(dialog).text,
      "after a reload the saved text shows",
    ).toHaveValue(typedText);
    await expect(
      dialog.getByText(KEPT_LINE),
      "nothing kept comes back after a save",
    ).toHaveCount(0);
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await removeCard(page, made);
  });
});
