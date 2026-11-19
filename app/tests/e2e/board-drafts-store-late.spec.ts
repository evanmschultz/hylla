import type {
  APIRequestContext,
  Locator,
  Page,
  TestInfo,
} from "@playwright/test";
import { BACKEND_ADDR, BACKEND_URL } from "./backend";
import { clearCardDrafts } from "./board-drafts";
import { ownCard } from "./board-own-card";
import { ownStamp } from "./board-own-column";
import { boardTile } from "./board-tile";
import { openPinnedBox } from "./card-box";
import { RECOVERY_HANDLER } from "./recovery-store";
import { expect, test } from "./strict-page";
import {
  GRAPH_ROUTES,
  installTauriShellBridge,
  KANBAN_ROUTES,
} from "./tauri-shell-bridge";
import {
  type ConnectedSession,
  connectSession,
  settingsSet,
  workWrites,
} from "./work-writes";

/**
 * A CARD'S COMMENT BOX KEEPS WHAT IS TYPED WHILE THIS DEVICE'S DRAFTS ARE
 * SHUT, against the LIVE devserver (`fieldDraft.ts`, `keptPick.ts`).
 *
 * The board page's drafts open late because the test holds the page's own
 * `GET /recovery` until the person has typed; in the app the drafts never
 * open because an init script makes every `hylla_recovery_load` the page
 * sends throw.
 *
 * The page waits 10 seconds for a load (`HTTP_TIMEOUT_MS`) and asks once more
 * 2 seconds after one fails (`LOAD_AGAIN_MS`). A hold longer than both is a
 * store that did not open, and the late cases fail on it.
 *
 * The board page mounts no notice layer, so the case that needs the notice
 * runs in the app, with the board beside the tabs.
 *
 * Each test makes its own card, and clears the board's drafts on it at its end.
 */

const KANBAN_URL = "/kanban.html";
const FIRST_SCREEN = "/?artifact_id=hylla-fixture/e2e-seed&branch=main";

/** What the page says while its drafts did not open (`sayNotOpened` in `fieldDraft.ts`). */
const NOT_OPENED = "Your saved drafts could not be opened";
const NOT_OPENED_DETAIL = "What you type is not kept until they open.";

const WORDS = "Typed while this device's drafts were still shut.";
/**
 * The start of the name of who writes on the card: the case adds its own
 * stamp and holds the name as a live session, so the box's "To" list offers
 * it.
 */
const WRITER = "e2e-late-writer";
/** The window property counting the page's loads of its drafts. */
const LOAD_ASKS = "__e2eRecoveryLoadAsks";

/** A card of this test's own. */
function makeCard(info: TestInfo, what: string) {
  return ownCard(info, what, {
    column: "backlog",
    title: "Drafts shut",
    body: "Made by board-drafts-store-late.spec.ts.",
  });
}

/**
 * Holds every load of the page's drafts until `open` is called; a load asked
 * after that goes through at once. `asked` counts the loads held.
 */
async function holdStoreLoad(
  page: Page,
): Promise<{ asked: () => number; open: () => void }> {
  let open = (): void => {};
  const opened = new Promise<void>((resolve) => {
    open = resolve;
  });
  let asked = 0;
  await page.route(
    (url) => url.pathname === "/recovery",
    async (route) => {
      if (route.request().method() !== "GET") {
        await route.fallback();
        return;
      }
      asked += 1;
      await opened;
      // A load the page gave up on at its deadline cannot go on; its second
      // try is held here too.
      await route.fallback().catch(() => {});
    },
  );
  return { asked: () => asked, open };
}

/**
 * Runs in the page. Every load of the drafts throws, as a store whose folder
 * cannot be read does; every other command is the context's own store's.
 */
function failStoreLoad([handler, asks]: [string, string]): void {
  const w = window as unknown as Record<string, unknown>;
  const store = w[handler] as (
    cmd: string,
    args: Record<string, unknown>,
  ) => unknown;
  w[asks] = 0;
  w[handler] = (cmd: string, args: Record<string, unknown>): unknown => {
    if (cmd !== "hylla_recovery_load") return store(cmd, args);
    w[asks] = (w[asks] as number) + 1;
    throw new Error("the recovery folder cannot be read");
  };
}

/** The comment box's record, as this device's store holds it. */
async function commentRecord(
  request: APIRequestContext,
  session: string,
  cardId: string,
): Promise<Record<string, unknown> | null> {
  const res = await request.get(`${BACKEND_URL}/recovery`, {
    params: { session },
  });
  expect(res.ok(), `GET /recovery → ${res.status()}`).toBe(true);
  const loaded = (await res.json()) as {
    records: { key: string; body: Record<string, unknown> }[];
  };
  const key = `comment/${encodeURIComponent(cardId)}`;
  return loaded.records.find((r) => r.key === key)?.body ?? null;
}

/** The comment box's words, as this device's store holds them. */
async function keptWords(
  request: APIRequestContext,
  session: string,
  cardId: string,
): Promise<unknown> {
  return (await commentRecord(request, session, cardId))?.text ?? null;
}

/** The names a kept "To" part holds; none when it holds none. */
function keptNames(record: Record<string, unknown> | null): unknown {
  const to = record?.to;
  if (typeof to !== "string") return [];
  try {
    return (JSON.parse(to) as { names?: unknown }).names ?? [];
  } catch {
    return [];
  }
}

/** The board's draft for the comment on `cardId`, as any device reads it. */
async function boardDraftOf(
  request: APIRequestContext,
  cardId: string,
): Promise<{ text: string } | null> {
  const res = await request.post(`${BACKEND_URL}/draft_get`, {
    data: { card_id: cardId },
  });
  expect(res.ok(), `POST /draft_get → ${res.status()}`).toBe(true);
  return (await res.json()) as { text: string } | null;
}

/**
 * Opens the card from the board page as a person does, and opens its pinned
 * box. `fresh` loads the board first; otherwise the page was just reloaded.
 */
async function openCard(
  page: Page,
  cardId: string,
  fresh: boolean,
): Promise<Locator> {
  if (fresh) await page.goto(KANBAN_URL);
  const opener = await boardTile(page, cardId);
  await expect(opener).toBeVisible({ timeout: 30_000 });
  await opener.click();
  const detail = page.getByTestId("kanban-card-detail");
  await expect(detail).toHaveAttribute("data-card-id", cardId);
  await openPinnedBox(detail);
  return detail;
}

/** Opens the board beside the tabs from the command palette, then the card. */
async function openCardInApp(page: Page, cardId: string): Promise<Locator> {
  await page.goto(FIRST_SCREEN);
  // A narrow window keeps the palette one menu away, under More.
  const palette = page.getByRole("button", { name: "Command palette" });
  const more = page.getByRole("button", { name: "More", exact: true });
  await expect(palette.or(more).first()).toBeVisible();
  if (await palette.isVisible()) await palette.click();
  else {
    await more.click();
    await page.getByRole("menuitem", { name: /Command palette/ }).click();
  }
  await page.getByPlaceholder("Type a command").fill("Open the board");
  await page
    .getByRole("option", { name: "Open the board", exact: true })
    .click();
  const board = page.locator(
    '[data-main-view="board"] [data-feature-surface="kanban"]',
  );
  const opener = await boardTile(board, cardId, { firstRead: 60_000 });
  await expect(opener).toBeAttached({ timeout: 60_000 });
  await opener.scrollIntoViewIfNeeded();
  await opener.click();
  const detail = board.getByTestId("kanban-card-detail");
  await expect(detail).toHaveAttribute("data-card-id", cardId);
  await openPinnedBox(detail);
  return detail;
}

function commentBox(detail: Locator): Locator {
  return detail.getByTestId("kanban-comment-form").locator("textarea");
}

/** The row naming whom the comment box goes to. */
function recipientsRow(detail: Locator): Locator {
  return detail
    .getByTestId("kanban-comment-form")
    .locator("[data-recipients]")
    .filter({ visible: true })
    .first();
}

/**
 * Adds `name` to whom the box's draft goes, through the "To" row's list. The
 * row is an Add button, or one button naming everyone where room is short.
 */
async function addRecipient(
  page: Page,
  detail: Locator,
  name: string,
): Promise<void> {
  const form = detail.getByTestId("kanban-comment-form");
  await form
    .locator(
      '[data-testid="composer-to-add"], [data-testid="composer-to-folded"], [data-testid="composer-to-line"]',
    )
    .filter({ visible: true })
    .first()
    .click();
  const menu = page.getByRole("menu");
  await expect(menu).toBeVisible();
  const item = menu.getByRole("menuitemcheckbox", { name, exact: true });
  await expect(item).toBeVisible();
  // A press on a name already picked would take it off.
  if ((await item.getAttribute("aria-checked")) !== "true") await item.click();
  await expect(recipientsRow(detail)).toHaveAttribute(
    "data-recipients",
    new RegExp(`"${name}"`),
  );
  // With room the list stays open for more names and Escape closes it; where
  // the first name folds the row, the list shuts with its button.
  await expect(async () => {
    if (await menu.isVisible()) await page.keyboard.press("Escape");
    await expect(menu).toBeHidden({ timeout: 1_000 });
  }).toPass();
}

test.describe("the comment box while this device's drafts are shut (live devserver)", () => {
  /** The sessions a case holds, ended once it is over, passed or not. */
  const held: ConnectedSession[] = [];
  test.afterEach(async () => {
    await Promise.all(held.splice(0).map((s) => s.end()));
  });

  test("words typed before the drafts open stay in the box, are kept once they open, and outlive a reload", async ({
    page,
    recoverySession,
  }, testInfo) => {
    const card = makeCard(testInfo, "late-words");
    const store = await holdStoreLoad(page);
    let detail = await openCard(page, card.id, true);
    await expect
      .poll(store.asked, { message: "the page asked for its drafts" })
      .toBeGreaterThan(0);

    const box = commentBox(detail);
    await box.fill(WORDS);
    await expect(box).toHaveValue(WORDS);
    expect(
      await commentRecord(page.request, recoverySession, card.id),
      "nothing is kept on the device while its drafts are shut",
    ).toBeNull();

    store.open();
    await expect
      .poll(() => keptWords(page.request, recoverySession, card.id), {
        message: "the words typed while shut are kept once the drafts open",
      })
      .toBe(WORDS);
    await expect(box, "the box still shows the typed words").toHaveValue(WORDS);

    await page.reload();
    detail = await openCard(page, card.id, false);
    await expect(
      commentBox(detail),
      "the typed words are back after a reload",
    ).toHaveValue(WORDS);

    // The box emptied: the device's copy and the board's draft go with it.
    await commentBox(detail).fill("");
    await expect
      .poll(() => keptWords(page.request, recoverySession, card.id), {
        message: "the emptied box keeps no words on the device",
      })
      .toBeNull();
    await expect
      .poll(() => boardDraftOf(page.request, card.id), {
        message: "the emptied box's draft is gone from the board",
        timeout: 15_000,
      })
      .toBeNull();
    await clearCardDrafts(page.request, card.id);
  });

  test("drafts that never open: the typed words stay in the box, and the page says they are not kept", async ({
    page,
    viewport,
    browserErrors,
  }, testInfo) => {
    test.skip(
      viewport?.width !== 1280,
      "the board beside the tabs: the 1280x800 project runs it",
    );
    // `sayNotOpened` logs the failure it shows.
    browserErrors.expect(/\[hylla\] the recovery store did not open/);
    const card = makeCard(testInfo, "shut-words");
    await installTauriShellBridge(page, BACKEND_ADDR, {
      ...KANBAN_ROUTES,
      ...GRAPH_ROUTES,
    });
    // After the bridge, so it wraps the store the bridge installed.
    await page.addInitScript(failStoreLoad, [RECOVERY_HANDLER, LOAD_ASKS] as [
      string,
      string,
    ]);
    const detail = await openCardInApp(page, card.id);

    const box = commentBox(detail);
    await box.fill(WORDS);
    const notice = page
      .locator("[data-sonner-toast]")
      .filter({ hasText: NOT_OPENED });
    await expect(notice, "the page says its drafts did not open").toBeVisible();
    await expect(notice).toContainText(NOT_OPENED_DETAIL);
    await expect(
      notice.getByRole("button", { name: "Try again" }),
    ).toBeVisible();
    expect(
      await page.evaluate(
        (asks) => (window as unknown as Record<string, unknown>)[asks],
        LOAD_ASKS,
      ),
      "the page asked for its drafts once, then once more",
    ).toBe(2);
    await expect(box, "the typed words stay in the box").toHaveValue(WORDS);

    await clearCardDrafts(page.request, card.id);
  });

  test("a recipient picked before the drafts open is still picked once they open", async ({
    page,
    recoverySession,
  }, testInfo) => {
    const card = makeCard(testInfo, "late-to");
    // The "To" list offers only the names an agent holds now, and a name is
    // held by one session at a time: this case holds a name of its own
    // before the card is opened.
    const writer = `${WRITER}-${ownStamp(testInfo)}`;
    settingsSet("board.channel", { poll_interval_ms: 200 });
    held.push(await connectSession(writer));
    workWrites(
      [
        [
          "hylla_card_comment",
          {
            card_id: card.key,
            agent_id: writer,
            body: "A comment from the name the box offers.",
          },
        ],
      ],
      { cardKey: card.key, agentId: writer },
    );
    const store = await holdStoreLoad(page);
    const detail = await openCard(page, card.id, true);
    await expect
      .poll(store.asked, { message: "the page asked for its drafts" })
      .toBeGreaterThan(0);

    await addRecipient(page, detail, writer);
    expect(
      await commentRecord(page.request, recoverySession, card.id),
      "nothing is kept on the device while its drafts are shut",
    ).toBeNull();

    store.open();
    await expect
      .poll(
        async () =>
          keptNames(
            await commentRecord(page.request, recoverySession, card.id),
          ),
        { message: "the pick made while shut is kept once the drafts open" },
      )
      .toEqual(expect.arrayContaining([writer]));
    await expect(
      recipientsRow(detail),
      "the box still goes to the name picked",
    ).toHaveAttribute("data-recipients", new RegExp(`"${writer}"`));

    await clearCardDrafts(page.request, card.id);
  });
});
