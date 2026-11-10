import type { KanbanFreeCard } from "../../src/lib/hylla/types";
import { BACKEND_URL } from "./backend";
import { openCardHeader, pickCardAction } from "./card-box";
import {
  expect,
  type Locator,
  type Page,
  type Request,
  type TestInfo,
  test,
} from "./protocol-capture";

const endpoint = (request: Request, path: string) => {
  const url = new URL(request.url());
  return url.origin === BACKEND_URL && url.pathname === path;
};

async function readCard(page: Page, id: string): Promise<KanbanFreeCard> {
  const response = await page.request.get(`${BACKEND_URL}/kanban_card`, {
    params: { id },
  });
  expect(response.ok(), await response.text()).toBe(true);
  const { free_card } = (await response.json()) as {
    free_card: KanbanFreeCard;
  };
  expect(free_card.id).toBe(id);
  return free_card;
}

async function mint(page: Page, info: TestInfo): Promise<KanbanFreeCard> {
  const key =
    `e2e-edit-version-${info.project.name}-${info.testId}-${info.retry}-${Date.now().toString(36)}`.toLowerCase();
  // The HTTP route writes as the current person; the CLI fixture's maker is
  // a different actor and would not expose the person's text editor.
  const made = await page.request.post(`${BACKEND_URL}/card_create`, {
    data: {
      key,
      title: `Edit version ${key}`,
      body: "Original words, kept unless this test changes them.",
      column: "backlog",
      to: ["orchestrator"],
    },
  });
  expect(made.ok(), await made.text()).toBe(true);
  return readCard(page, ((await made.json()) as { node_id: string }).node_id);
}

async function drawn(page: Page): Promise<void> {
  await page.evaluate(
    () =>
      new Promise<void>((done) =>
        requestAnimationFrame(() => requestAnimationFrame(() => done())),
      ),
  );
}

async function openCard(page: Page, card: KanbanFreeCard): Promise<Locator> {
  await page.goto("/kanban.html");
  const whole = page.waitForResponse(
    (r) =>
      endpoint(r.request(), "/kanban_card") &&
      new URL(r.url()).searchParams.get("id") === card.id,
  );
  await page.locator(`[data-board-card-id="${card.id}"]`).click({
    timeout: 30_000,
  });
  const response = await whole;
  expect(response.ok()).toBe(true);
  expect(
    ((await response.json()) as { free_card: KanbanFreeCard }).free_card,
  ).toMatchObject({ id: card.id, version: card.version });
  const detail = page.getByTestId("kanban-card-detail");
  await expect(detail).toHaveAttribute("data-card-id", card.id);
  await expect(detail.getByTestId("kanban-thread-loading")).toHaveCount(0);
  await openCardHeader(detail);
  await expect(
    detail.getByRole("button", { name: "Edit title and text" }),
  ).toBeVisible();
  await drawn(page);
  return detail;
}

const BOARD_READ = "/kanban_board_since";
const WHOLE_READ = "/kanban_card";

/**
 * Holds the named read paths behind the acknowledged write. By default both,
 * so the card can only be right from what the write answered.
 */
async function holdReads(
  page: Page,
  id: string,
  paths: readonly string[] = [BOARD_READ, WHOLE_READ],
) {
  let release!: () => void;
  const released = new Promise<void>((resolve) => {
    release = resolve;
  });
  const received = new Set<string>();
  const matches = (url: URL) =>
    url.origin === BACKEND_URL &&
    paths.includes(url.pathname) &&
    (url.pathname !== WHOLE_READ || url.searchParams.get("id") === id);
  await page.route(matches, async (route) => {
    const response = await route.fetch();
    expect(response.ok(), await response.text()).toBe(true);
    received.add(new URL(route.request().url()).pathname);
    await released;
    await route.fulfill({ response });
  });
  return {
    received,
    async release() {
      release();
      await page.unrouteAll({ behavior: "wait" });
    },
  };
}

async function move(page: Page, detail: Locator, before: KanbanFreeCard) {
  const acknowledged = page.waitForResponse((r) =>
    endpoint(r.request(), "/card_move"),
  );
  await pickCardAction(page, detail, "Move right to Ready");
  const response = await acknowledged;
  expect(response.ok(), await response.text()).toBe(true);
  const outcome = (await response.json()) as { version: string };
  expect(outcome.version).not.toBe(before.version);
  await expect(detail.getByTestId("kanban-answer-status")).toHaveText(
    "Moved to Ready.",
  );
  const moved = await readCard(page, before.id);
  expect(moved).toMatchObject({ version: outcome.version, column: "ready" });
  return moved;
}

// Thread entries and receipt counters may advance independently. These are
// the card fields an edit must not silently overwrite.
function content(card: KanbanFreeCard) {
  return {
    title: card.title,
    body: card.body,
    to: card.to,
    column: card.column,
    author: card.author,
    branch: card.branch,
    pinned: card.pinned,
    parent: card.parent,
    kind: card.kind,
    colour: card.colour,
    attachments: card.attachments,
  };
}

async function save(
  page: Page,
  dialog: Locator,
  card: KanbanFreeCard,
  edit: { title?: string; body?: string; to?: string[] },
) {
  const sent = page.waitForRequest((r) => endpoint(r, "/card_edit"));
  const answered = page.waitForResponse((r) =>
    endpoint(r.request(), "/card_edit"),
  );
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  const request = await sent;
  // Assert the request first: dialog closure alone can hide a wrong base.
  expect(request.postDataJSON()).toEqual({
    card_id: card.id,
    card_version: card.version,
    ...edit,
  });
  const response = await answered;
  expect(response.ok(), await response.text()).toBe(true);
  const outcome = (await response.json()) as { version: string };
  expect(outcome.version).not.toBe(card.version);
  await expect(dialog).toBeHidden();
  const after = await readCard(page, card.id);
  expect(after.version).toBe(outcome.version);
  expect(content(after)).toEqual({ ...content(card), ...edit });
  return after;
}

test.describe("card editor versions against the real backend", () => {
  test("text opened after a move uses its acknowledged version, including a consecutive edit", async ({
    page,
  }, info) => {
    const before = await mint(page, info);
    const detail = await openCard(page, before);
    const held = await holdReads(page, before.id);
    try {
      let latest = await move(page, detail, before);
      // The full-card read depends on the board delta landing. Holding that
      // delta keeps the board stale; both read routes remain intercepted.
      await expect
        .poll(() => held.received.has("/kanban_board_since"), {
          timeout: 30_000,
        })
        .toBe(true);
      await detail.getByRole("button", { name: "Edit title and text" }).click();
      const dialog = page.getByRole("dialog", { name: "Title and text" });
      await expect(dialog.getByLabel("Title", { exact: true })).toHaveValue(
        before.title,
      );
      await expect(dialog.getByLabel("Text", { exact: true })).toHaveValue(
        before.body,
      );
      const edit = {
        title: `${before.title} revised`,
        body: "Accepted words after the move.",
      };
      await dialog.getByLabel("Title", { exact: true }).fill(edit.title);
      await dialog.getByLabel("Text", { exact: true }).fill(edit.body);
      latest = await save(page, dialog, latest, edit);

      // Reopening must use accepted content too, not an updated version on
      // top of the old title and text while the reads are still held.
      await detail.getByRole("button", { name: "Edit title and text" }).click();
      await expect(dialog.getByLabel("Title", { exact: true })).toHaveValue(
        edit.title,
      );
      await expect(dialog.getByLabel("Text", { exact: true })).toHaveValue(
        edit.body,
      );
      const next = { body: "A second accepted edit without a refresh." };
      await dialog.getByLabel("Text", { exact: true }).fill(next.body);
      latest = await save(page, dialog, latest, next);
      expect(latest.title).toBe(edit.title);
    } finally {
      await held.release();
    }
  });

  test("recipients opened after a move use its acknowledged version and reopen with accepted names", async ({
    page,
  }, info) => {
    const before = await mint(page, info);
    const detail = await openCard(page, before);
    const held = await holdReads(page, before.id);
    try {
      let latest = await move(page, detail, before);
      // The full-card read depends on the board delta landing. Holding that
      // delta keeps the board stale; both read routes remain intercepted.
      await expect
        .poll(() => held.received.has("/kanban_board_since"), {
          timeout: 30_000,
        })
        .toBe(true);
      const trigger = detail.getByRole("button", {
        name: "Change who gets this card",
      });
      await trigger.click();
      const dialog = page.getByRole("dialog", { name: "Who gets this card" });
      const checked = dialog.getByRole("checkbox", { checked: true });
      await expect(checked).toHaveCount(1);
      const name = (await checked.locator("..").innerText()).trim();
      const recipient = dialog.getByRole("checkbox", { name, exact: true });
      await recipient.uncheck();
      latest = await save(page, dialog, latest, { to: [] });
      await trigger.click();
      await expect(recipient).not.toBeChecked();
      await recipient.check();
      await save(page, dialog, latest, { to: [name] });
    } finally {
      await held.release();
    }
  });

  test("an already-open text draft keeps its captured version when a remote edit arrives", async ({
    page,
  }, info) => {
    const before = await mint(page, info);
    const detail = await openCard(page, before);
    await detail.getByRole("button", { name: "Edit title and text" }).click();
    const dialog = page.getByRole("dialog", { name: "Title and text" });
    const local = {
      title: `${before.title} local`,
      body: "Unsaved local words.",
    };
    await dialog.getByLabel("Title", { exact: true }).fill(local.title);
    await dialog.getByLabel("Text", { exact: true }).fill(local.body);
    const remote = {
      title: `${before.title} remote`,
      body: "Saved on the other device.",
    };
    const changed = await page.request.post(`${BACKEND_URL}/card_edit`, {
      data: { card_id: before.id, card_version: before.version, ...remote },
    });
    expect(changed.ok(), await changed.text()).toBe(true);
    const remoteCard = await readCard(page, before.id);
    expect(remoteCard.version).not.toBe(before.version);
    expect(content(remoteCard)).toEqual({ ...content(before), ...remote });
    // This heading is outside the draft. It proves the new read reached the
    // rendered card before Save, rather than merely existing on the server.
    await expect(detail.getByTestId("kanban-card-head-toggle")).toContainText(
      remote.title,
      { timeout: 30_000 },
    );
    await expect(dialog.getByLabel("Title", { exact: true })).toHaveValue(
      local.title,
    );
    await expect(dialog.getByLabel("Text", { exact: true })).toHaveValue(
      local.body,
    );
    const sent = page.waitForRequest((r) => endpoint(r, "/card_edit"));
    const answered = page.waitForResponse((r) =>
      endpoint(r.request(), "/card_edit"),
    );
    await dialog.getByRole("button", { name: "Save", exact: true }).click();
    expect((await sent).postDataJSON()).toEqual({
      card_id: before.id,
      card_version: before.version,
      ...local,
    });
    const refused = await answered;
    expect(refused.ok()).toBe(false);
    expect(await refused.text()).toContain("reload and try again");
    const alert = dialog.getByRole("alert");
    await expect(alert).toHaveAttribute("data-tone", "error");
    await expect(alert).toContainText("changed on the other device");
    await expect(dialog.getByLabel("Title", { exact: true })).toHaveValue(
      local.title,
    );
    await expect(dialog.getByLabel("Text", { exact: true })).toHaveValue(
      local.body,
    );
    const after = await readCard(page, before.id);
    expect(after.version).toBe(remoteCard.version);
    expect(content(after)).toEqual(content(remoteCard));
  });

  test("editors opened while only the whole read is held use the board's version", async ({
    page,
  }, info) => {
    const before = await mint(page, info);
    const detail = await openCard(page, before);
    const held = await holdReads(page, before.id, [WHOLE_READ]);
    const notice = detail.getByTestId("kanban-thread-stale");
    try {
      let latest = await move(page, detail, before);
      await expect(notice).toBeVisible({ timeout: 30_000 });
      await expect.poll(() => held.received.has(WHOLE_READ)).toBe(true);

      await detail.getByRole("button", { name: "Edit title and text" }).click();
      const text = page.getByRole("dialog", { name: "Title and text" });
      const edit = {
        title: `${before.title} revised`,
        body: "Accepted words while the thread is on its way.",
      };
      await text.getByLabel("Title", { exact: true }).fill(edit.title);
      await text.getByLabel("Text", { exact: true }).fill(edit.body);
      latest = await save(page, text, latest, edit);

      await detail
        .getByRole("button", { name: "Change who gets this card" })
        .click();
      const names = page.getByRole("dialog", { name: "Who gets this card" });
      const checked = names.getByRole("checkbox", { checked: true });
      await expect(checked).toHaveCount(1);
      const name = (await checked.locator("..").innerText()).trim();
      await names.getByRole("checkbox", { name, exact: true }).uncheck();
      await save(page, names, latest, { to: [] });
    } finally {
      await held.release();
    }
    await expect(notice).toHaveCount(0, { timeout: 30_000 });
  });

  test("a whole read newer than the board's copy is refused, keeping the words, then opens from the next read", async ({
    page,
  }, info) => {
    const before = await mint(page, info);
    await page.goto("/kanban.html");
    const tile = page.locator(`[data-board-card-id="${before.id}"]`);
    await expect(tile).toBeVisible({ timeout: 30_000 });
    const held = await holdReads(page, before.id, [BOARD_READ]);
    const remote = {
      title: `${before.title} remote`,
      body: "Saved on the other device.",
    };
    const detail = page.getByTestId("kanban-card-detail");
    const dialog = page.getByRole("dialog", { name: "Title and text" });
    let remoteCard!: KanbanFreeCard;
    try {
      const changed = await page.request.post(`${BACKEND_URL}/card_edit`, {
        data: { card_id: before.id, card_version: before.version, ...remote },
      });
      expect(changed.ok(), await changed.text()).toBe(true);
      remoteCard = await readCard(page, before.id);

      const whole = page.waitForResponse(
        (r) =>
          endpoint(r.request(), WHOLE_READ) &&
          new URL(r.url()).searchParams.get("id") === before.id,
      );
      await tile.click({ timeout: 30_000 });
      const read = (await (await whole).json()) as {
        free_card: KanbanFreeCard;
      };
      expect(read.free_card.version).toBe(remoteCard.version);
      await expect(detail).toHaveAttribute("data-card-id", before.id);
      await expect(detail.getByTestId("kanban-thread-stale")).toBeVisible();
      await openCardHeader(detail);
      await detail.getByRole("button", { name: "Edit title and text" }).click();
      await expect(dialog.getByLabel("Title", { exact: true })).toHaveValue(
        before.title,
      );
      const words = "Words kept through the refusal.";
      await dialog.getByLabel("Text", { exact: true }).fill(words);
      const sent = page.waitForRequest((r) => endpoint(r, "/card_edit"));
      const answered = page.waitForResponse((r) =>
        endpoint(r.request(), "/card_edit"),
      );
      await dialog.getByRole("button", { name: "Save", exact: true }).click();
      expect((await sent).postDataJSON()).toEqual({
        card_id: before.id,
        card_version: before.version,
        body: words,
      });
      const refused = await answered;
      expect(refused.ok()).toBe(false);
      expect(await refused.text()).toContain("reload and try again");
      await expect(dialog.getByRole("alert")).toContainText(
        "changed on the other device",
      );
      await expect(dialog.getByLabel("Text", { exact: true })).toHaveValue(
        words,
      );
      expect(content(await readCard(page, before.id))).toEqual(
        content(remoteCard),
      );
    } finally {
      await held.release();
    }
    await expect(detail.getByTestId("kanban-card-head-toggle")).toContainText(
      remote.title,
      { timeout: 30_000 },
    );
    await expect(detail.getByTestId("kanban-thread-stale")).toHaveCount(0, {
      timeout: 30_000,
    });
    await dialog.getByRole("button", { name: "Cancel", exact: true }).click();
    await expect(dialog).toBeHidden();
    await detail.getByRole("button", { name: "Edit title and text" }).click();
    await expect(dialog.getByLabel("Title", { exact: true })).toHaveValue(
      remote.title,
    );
    const next = { body: "Words on the version the board now holds." };
    await dialog.getByLabel("Text", { exact: true }).fill(next.body);
    await save(page, dialog, remoteCard, next);
  });
});
