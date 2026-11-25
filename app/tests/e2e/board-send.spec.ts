import { type ChildProcess, spawn, spawnSync } from "node:child_process";
import { HYLLA_CLI, pinnedBinary } from "../e2e-bins";
import { transitionsDone } from "./a11y-ipc";
import { AxeBuilder } from "./a11y-scan";
import { BACKEND_URL } from "./backend";
import { boardTile } from "./board-tile";
import { openPinnedBox } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import {
  expect,
  type Locator,
  type Page,
  type TestInfo,
  test,
} from "./protocol-capture";
import {
  cliEnv,
  connectSession,
  serveFolder,
  settingsSet,
  workWrite,
  workWrites,
} from "./work-writes";

/**
 * WHAT THE PERSON WRITES ON THE BOARD GOES TO WHOM THEY PICK, against
 * the live devserver at every viewport: the "To" row starts at the card's
 * own recipients, Respond and Respond all address exactly whom they say,
 * the requests the screen sends carry exactly those names,
 * and the card says how far each item has got.
 *
 * The last case runs the product's own `hylla serve --board-channel` as a
 * long-running session against the same work graph: the comment the screen
 * sent reaches it, the card then reads "Delivered to …", and its ack turns
 * that into "Received by …".
 *
 * Each case mints its own card and its own agent names, so no other spec,
 * project or channel session reads them.
 */

const KANBAN_URL = "/kanban.html";
const ORCH = "e2e-orchestrator";
const WCAG = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"];
const CHANNEL_METHOD = "notifications/claude/channel";

interface BoardRead {
  person?: string | null;
  recipients_default?: string[];
  participants?: string[];
  aliases?: Record<string, string>;
  free_cards: { id: string; version: string; writers?: string[] }[];
}

/**
 * The default recipients as the composer shows them: each by the name it
 * goes by now, once, never the person, and only those the board's
 * participants hold where the read lists them.
 */
function shownDefaults(read: BoardRead): string[] {
  const person = read.person ?? null;
  const now = (name: string) => read.aliases?.[name] ?? name;
  const offered = (read.participants ?? []).map(now);
  const out: string[] = [];
  for (const name of read.recipients_default ?? []) {
    const current = now(name);
    if (offered.length > 0 && !offered.includes(current)) continue;
    if (current !== person && !out.includes(current)) out.push(current);
  }
  return out;
}

/** The board as the desktop serves it to the screen. */
async function boardRead(page: Page): Promise<BoardRead> {
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
  return (await res.json()) as BoardRead;
}

/** A short stamp no other project, test or retry shares. */
function stamp(info: TestInfo): string {
  const raw = `${info.project.name}-${info.testId}-${info.retry}-${Date.now().toString(36)}`;
  let h = 0;
  for (const c of raw) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return `${h.toString(36)}${Date.now().toString(36).slice(-4)}`;
}

/**
 * A board card made by the orchestrator, with one comment from each of two
 * agents, each written by a serve pinned to the card and that agent.
 */
function mint(info: TestInfo): {
  key: string;
  id: string;
  title: string;
  builder: string;
  reviewer: string;
  /** The builder's comment's node id: folded at open, so its words are not drawn. */
  builtId: string;
} {
  const s = stamp(info);
  const key = `e2e-send-${s}`;
  const builder = `e2e-builder-${s}`;
  const reviewer = `e2e-reviewer-${s}`;
  const title = `Send ${s}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: ORCH,
    column: "backlog",
    title,
    body: "Minted by board-send.spec.ts.",
  }) as { node_id: string };
  const [builtId] = (
    [
      [builder, "Built it."],
      [reviewer, "Reviewed it."],
    ] as const
  ).map(
    ([agentId, body]) =>
      (
        workWrites(
          [["hylla_card_comment", { card_id: key, agent_id: agentId, body }]],
          { cardKey: key, agentId },
        )[0] as { node_id: string }
      ).node_id,
  );
  return { key, id: card.node_id, title, builder, reviewer, builtId };
}

async function openCard(page: Page, id: string): Promise<Locator> {
  await page.goto(KANBAN_URL);
  const opener = await boardTile(page, id);
  await expect(opener).toBeAttached({ timeout: 30_000 });
  await opener.scrollIntoViewIfNeeded();
  await opener.click();
  const detail = page.getByTestId("kanban-card-detail");
  await expect(detail).toBeVisible();
  // These cases write in the box, which the person opens first.
  await openPinnedBox(detail);
  return detail;
}

/**
 * Whom a composer's "To" row addresses, in order: its chips, or the names a
 * folded row carries. Each shown chip must agree with the row.
 */
async function chips(form: Locator): Promise<string[]> {
  const to = form.locator("[data-composer-to]");
  const names = JSON.parse(
    (await to.getAttribute("data-recipients")) ?? "null",
  ) as string[];
  const shown = await to
    .locator("[data-recipient]")
    .evaluateAll((els) =>
      els.map((e) => e.getAttribute("data-recipient") ?? ""),
    );
  if ((await to.getAttribute("data-composer-to-folded")) === null)
    expect(shown).toEqual(names);
  else expect(shown).toEqual([]);
  return names;
}

/**
 * The pinned box's "To" row is in sight with focus in the box: one line,
 * inside the pinned area and the window, drawn on top, and saying every name
 * (a folded row names them all to a screen reader and in its list).
 */
async function toRowInSight(form: Locator, names: string[]) {
  const to = form.locator("[data-composer-to]");
  const seen = await to.evaluate((row) => {
    const dock = row.closest("[data-card-dock]");
    if (dock === null) return "no pinned area";
    const area = dock.getBoundingClientRect();
    const inside = (r: DOMRect) =>
      r.top >= Math.max(area.top, 0) - 1 &&
      r.bottom <= Math.min(area.bottom, window.innerHeight) + 1 &&
      r.left >= area.left - 1 &&
      r.right <= area.right + 1;
    const parts: Element[] = [...row.querySelectorAll("button")];
    const label = row.querySelector("span");
    if (label !== null) parts.unshift(label);
    const lost = parts.filter((p) => {
      const r = p.getBoundingClientRect();
      if (!inside(r)) return true;
      const hit = document.elementFromPoint(
        r.left + r.width / 2,
        r.top + r.height / 2,
      );
      return hit === null || !p.contains(hit);
    });
    const first = parts[0].getBoundingClientRect();
    const oneLine = parts.every(
      (p) => p.getBoundingClientRect().top < first.bottom,
    );
    return JSON.stringify({
      lost: lost.map((p) => p.textContent),
      oneLine,
    });
  });
  expect(JSON.parse(seen)).toEqual({ lost: [], oneLine: true });
  const folded = form.getByTestId("composer-to-folded");
  if ((await folded.count()) > 0) {
    const words =
      names.length < 2
        ? names.join("")
        : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
    await expect(folded).toHaveAccessibleName(
      `To ${words}. Change who gets this`,
    );
    // Worded as the label line's "To" is, beside the row's own "To".
    await expect(folded).toHaveText(
      `${names[0]}${names.length < 2 ? "" : ` +${names.length - 1}`}`,
    );
  }
}

/** One comment in the thread, by its words: only an unfolded one shows them. */
function entry(detail: Locator, words: string): Locator {
  return detail.locator("[data-entry-id]").filter({ hasText: words });
}

/** One comment in the thread, by its node id, folded or not. */
function entryById(detail: Locator, id: string): Locator {
  return detail.locator(`[data-entry-id="${id}"]`);
}

async function picture(page: Page, info: TestInfo, name: string, of?: Locator) {
  await transitionsDone(page);
  const path = info.outputPath(`${name}-${info.project.name}.png`);
  if (of === undefined) await page.screenshot({ path });
  else await of.screenshot({ path });
}

/** Sends `text` from the comment box with the keyboard chord; answers the request's `to`. */
async function sendComment(page: Page, form: Locator, text: string) {
  await form.getByRole("textbox").fill(text);
  const sent = page.waitForRequest(
    (r) => r.method() === "POST" && r.url().endsWith("/card_comment"),
  );
  await form.getByRole("textbox").press("Control+Enter");
  const body = (await sent).postDataJSON() as { to: unknown; text: string };
  expect(body.text).toBe(text);
  return body.to;
}

/**
 * Sends the reply from the keyboard, so the focus that lands on the saved
 * line is drawn, as a person working by keyboard sees it.
 */
async function replyByKeyboard(page: Page, answer: Locator): Promise<void> {
  await answer.getByRole("button", { name: "Send reply" }).focus();
  await page.keyboard.press("Enter");
}

/**
 * "Reply saved." takes focus, and its ring keeps clear of its words and
 * stays inside the card's header, never across the header's rule onto the
 * heading under it.
 */
async function savedLineRinged(
  page: Page,
  info: TestInfo,
  detail: Locator,
  scheme: "light" | "dark",
): Promise<void> {
  const status = detail.getByTestId("kanban-answer-status");
  await expect(status).toHaveText("Reply saved.");
  await expect(status).toBeFocused();
  const ring = await status.evaluate((el) => {
    const box = el.getBoundingClientRect();
    const range = document.createRange();
    range.selectNodeContents(el);
    const words = range.getBoundingClientRect();
    const style = getComputedStyle(el);
    const offset = Number.parseFloat(style.outlineOffset);
    const width = Number.parseFloat(style.outlineWidth);
    // The ring's inner edge sits `-offset` inside the box, its outer edge
    // `offset + width` outside it.
    const inner = -offset;
    const out = offset + width;
    const header = el.closest(".border-b");
    if (header === null) throw new Error("the saved line is in no header");
    const rule =
      header.getBoundingClientRect().bottom -
      Number.parseFloat(getComputedStyle(header).borderBottomWidth);
    return {
      drawn: el.matches(":focus-visible") && width > 0,
      clearOfWords:
        Math.min(
          words.left - (box.left + inner),
          box.right - inner - words.right,
          words.top - (box.top + inner),
          box.bottom - inner - words.bottom,
        ) >= 2,
      aboveTheRule: box.bottom + Math.max(out, 0) <= rule,
    };
  });
  expect(ring).toEqual({ drawn: true, clearOfWords: true, aboveTheRule: true });
  await picture(
    page,
    info,
    `send-8-reply-saved-${scheme}`,
    status.locator("xpath=ancestor::*[contains(@class,'border-b')][1]"),
  );
}

async function axeClean(page: Page, include: string): Promise<void> {
  const axe = await new AxeBuilder({ page })
    .include(include)
    .withTags(WCAG)
    .analyze();
  expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
}

// Whole-body equality catches loss anywhere, not only at a visible prefix.
const RESPONSE_LOSS_BODY = [
  "START keyK — café / 東京 / é",
  ...Array.from(
    { length: 48 },
    (_, i) => `Before ${i + 1}: keep this whole line — naïve, Ελληνικά, 漢字.`,
  ),
  "MIDDLE keyK — neither half may disappear / مرحبا",
  ...Array.from(
    { length: 48 },
    (_, i) =>
      `After ${i + 1}: preserve whitespace and Unicode — résumé, 한국어.`,
  ),
  "FINAL keyK — the last line must survive / fin.",
].join("\n");

test.describe("who the person's writes go to (live devserver)", () => {
  for (const lost of [false, true]) {
    test(`comment commit with ${lost ? "lost" : "intact"} HTTP response preserves the whole body without a false not-saved claim`, async ({
      page,
    }, info) => {
      const card = mint(info);
      const detail = await openCard(page, card.id);
      const form = detail.getByTestId("kanban-comment-form");
      const box = form.getByRole("textbox");
      await box.fill(RESPONSE_LOSS_BODY);
      await expect(box).toHaveValue(RESPONSE_LOSS_BODY);

      type Committed = { keyK: string; nodeId: string };
      let resolveCommit!: (value: Committed) => void;
      let rejectCommit!: (reason: unknown) => void;
      const committed = new Promise<Committed>((resolve, reject) => {
        resolveCommit = resolve;
        rejectCommit = reject;
      });
      // Install the rejection observer before the route can fail.
      const completion = committed.then(
        (value) => ({ value, error: undefined }),
        (error: unknown) => ({ value: undefined, error }),
      );
      let posts = 0;
      const readStored = async (nodeId: string): Promise<string> => {
        const response = await page.request.get(`${BACKEND_URL}/kanban_card`, {
          params: { id: card.id },
        });
        expect(response.ok()).toBe(true);
        const read = (await response.json()) as {
          free_card: { comments: { id: string; body: string }[] } | null;
        };
        const matches = read.free_card?.comments.filter((c) => c.id === nodeId);
        expect(matches).toHaveLength(1);
        return matches![0].body;
      };
      await page.route(`${BACKEND_URL}/card_comment`, async (route) => {
        try {
          posts += 1;
          const request = route.request();
          expect(request.method()).toBe("POST");
          const body = request.postDataJSON() as {
            card_id: string;
            key: string;
            text: string;
          };
          const keyK = body.key;
          expect(keyK).toBeTruthy();
          expect(body.card_id).toBe(card.id);
          expect(body.text).toBe(RESPONSE_LOSS_BODY);
          // Fetch executes the production write; no Hylla client or server is replaced.
          const response = await route.fetch({ maxRetries: 0 });
          expect(response.ok()).toBe(true);
          const saved = (await response.json()) as { node_id: string };
          expect(saved.node_id).toBeTruthy();
          // A separate real read proves persistence BEFORE the reply is dropped.
          expect(await readStored(saved.node_id)).toBe(RESPONSE_LOSS_BODY);
          if (lost) await route.abort("failed");
          else await route.fulfill({ response });
          resolveCommit({ keyK, nodeId: saved.node_id });
        } catch (error) {
          rejectCommit(error);
          await route.abort("failed");
        }
      });

      // After a lost reply the card checks, on its next read, whether the
      // comment was saved. Hold that read so the state before it is seen.
      let releaseReads = (): void => {};
      if (lost) {
        const held = new Promise<void>((resolve) => {
          releaseReads = resolve;
        });
        await page.route(
          (url) =>
            url.origin === BACKEND_URL && url.pathname === "/kanban_card",
          async (route) => {
            await held;
            await route.fallback();
          },
        );
      }

      await form
        .getByRole("button", { name: "Send comment", exact: true })
        .click();
      const result = await completion;
      if (result.error !== undefined) throw result.error;
      expect(result.value).toBeDefined();
      const saved = result.value!;
      expect(saved.keyK).toBeTruthy();
      // Require this send's outcome, not an unrelated draft-storage alert.
      if (lost) {
        await expect(
          form.locator('[role="alert"], [data-tone="error"]').filter({
            hasText: /Comment not saved|No reply yet/,
          }),
        ).toBeVisible();
        await expect(box).toHaveValue(RESPONSE_LOSS_BODY);
      } else {
        await expect(box).toHaveValue("");
      }
      expect(await readStored(saved.nodeId)).toBe(RESPONSE_LOSS_BODY);
      expect(posts).toBe(1);
      if (lost) {
        // The read finds the saved comment: the box clears, no second send.
        releaseReads();
        await expect(box).toHaveValue("");
        await expect(
          form.locator('[role="alert"], [data-tone="error"]').filter({
            hasText: /Comment not saved|No reply yet/,
          }),
        ).toHaveCount(0);
        await expect(
          detail.locator(`[data-entry-id="${saved.nodeId}"]`),
        ).toHaveCount(1);
        expect(posts).toBe(1);
      }
      await expect(box).toHaveValue("");
      await expect(
        form
          .locator('[role="alert"], [data-tone="error"]')
          .filter({ hasText: "Comment not saved" }),
      ).toHaveCount(0);
    });
  }

  test("the comment box starts at the card's own recipients; Respond and Respond all address exactly whom they say, by keyboard", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const { id, builder, reviewer, builtId } = mint(info);
    const before = await boardRead(page);
    const person = before.person ?? null;
    expect(
      person,
      "the devserver names who the person writes as",
    ).not.toBeNull();
    const defaults = shownDefaults(before);
    expect(
      defaults.length,
      "the devserver declares default recipients",
    ).toBeGreaterThan(0);
    // A reply starts with the card's own recipients (card 98ade94c item 4):
    // the person addresses the card to the defaults, as one made with no one
    // else picked is.
    const version = before.free_cards.find((c) => c.id === id)?.version;
    const addressed = await page.request.post(`${BACKEND_URL}/card_edit`, {
      data: { card_id: id, card_version: version, to: defaults },
    });
    expect(addressed.ok(), `POST /card_edit → ${addressed.status()}`).toBe(
      true,
    );

    const detail = await openCard(page, id);
    const form = detail.getByTestId("kanban-comment-form");
    const to = form.getByRole("group", { name: "To" });
    await expect(to).toBeVisible();
    expect(await chips(form)).toEqual(defaults);
    await axeClean(page, '[data-testid="kanban-card-detail"]');
    await picture(page, info, "send-1-to-default", form);

    // The Add menu offers the default recipients, never the person. This
    // run's two writers are no session an agent holds now, so it offers
    // neither; Respond still addresses them below.
    await form.getByRole("button", { name: "Add recipient" }).click();
    const menu = page.getByRole("menu");
    await expect(menu).toBeVisible();
    const offered = await menu.getByRole("menuitemcheckbox").allTextContents();
    expect(offered).toEqual(expect.arrayContaining(defaults));
    expect(offered).not.toContain(builder);
    expect(offered).not.toContain(reviewer);
    expect(offered).not.toContain(person);
    await axeClean(page, '[role="menu"]');
    await picture(page, info, "send-2-add-menu");
    await page.keyboard.press("Escape");
    await expect(menu).toBeHidden();

    // Keyboard only: Tab from the builder's comment reaches its line's fold
    // button, the line itself, then its Respond; Enter puts focus in the box,
    // addressed to the builder alone.
    const built = entryById(detail, builtId);
    await built.focus();
    await page.keyboard.press("Tab");
    // Folded or not as the card opened on its last comment.
    await expect(
      built.getByRole("button", {
        name: new RegExp(`^(Show|Hide) comment by ${builder}$`),
      }),
    ).toBeFocused();
    await page.keyboard.press("Tab");
    const respond = built.getByRole("button", {
      name: `Respond to ${builder}`,
    });
    await expect(respond).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(form.getByRole("textbox")).toBeFocused();
    expect(await chips(form)).toEqual([builder]);
    // Each chip's × is reachable and named, before the box. Where the chip
    // and Add would take two lines, the row is one button naming everyone.
    await page.keyboard.press("Shift+Tab");
    if ((await form.getByTestId("composer-to-folded").count()) > 0) {
      await expect(
        form.getByRole("button", {
          name: `To ${builder}. Change who gets this`,
        }),
      ).toBeFocused();
    } else {
      await expect(
        form.getByRole("button", { name: "Add recipient" }),
      ).toBeFocused();
      await page.keyboard.press("Shift+Tab");
      await expect(
        form.getByRole("button", { name: `Remove ${builder}` }),
      ).toBeFocused();
    }
    await picture(page, info, "send-3-respond-one", form);

    const respondText = `To the builder only ${stamp(info)}`;
    expect(await sendComment(page, form, respondText)).toEqual([builder]);
    const mine = entry(detail, respondText);
    await expect(mine).toBeVisible({ timeout: 30_000 });
    await expect(mine.locator("[data-delivery-state]")).toHaveText([
      `Not delivered to ${builder}`,
    ]);
    // Sent: the next comment starts at the default again.
    expect(await chips(form)).toEqual(defaults);
    // No Respond on the person's own comment.
    await expect(mine.getByRole("button", { name: /^Respond/ })).toHaveCount(0);
    await picture(page, info, "send-4-sent-not-delivered", mine);

    // Respond all: everyone who has written on the card but the person, and
    // no default added.
    const after = await boardRead(page);
    const writers = after.free_cards.find((c) => c.id === id)?.writers ?? [];
    const all = writers.filter((n) => n !== person);
    expect(all).toEqual(expect.arrayContaining([ORCH, builder, reviewer]));
    await entry(detail, "Reviewed it.")
      .getByRole("button", { name: /^Respond all/ })
      .click();
    await expect(form.getByRole("textbox")).toBeFocused();
    expect(await chips(form)).toEqual(all);
    // With every writer addressed, the row does not push the box out of the
    // pinned area: the "To" and every name stay in sight.
    await toRowInSight(form, all);
    if ((await form.getByTestId("composer-to-folded").count()) > 0) {
      // The full list is one press away, every name ticked. On a card that
      // leaves the box little room the press that opens it moves nothing:
      // its release never lands on a name in the menu.
      await form.getByTestId("composer-to-folded").click();
      const list = page.getByRole("menu");
      await expect(list).toBeVisible();
      const ticked = await list
        .getByRole("menuitemcheckbox", { checked: true })
        .allTextContents();
      expect(ticked).toEqual(expect.arrayContaining(all));
      expect(ticked).toHaveLength(all.length);
      await axeClean(page, '[role="menu"]');
      await picture(page, info, "send-5c-respond-all-list");
      await page.keyboard.press("Escape");
      await expect(list).toBeHidden();
      await form.getByRole("textbox").focus();
    }
    // A long comment grows the box: the row still stays in sight.
    await form
      .getByRole("textbox")
      .fill(Array.from({ length: 8 }, (_, i) => `Line ${i + 1}`).join("\n"));
    await toRowInSight(form, all);
    await picture(page, info, "send-5d-respond-all-long");
    await form.getByRole("textbox").fill("");
    await picture(page, info, "send-5-respond-all", form);
    // The whole window too: an element shot hides what else is drawn over it.
    await picture(page, info, "send-5b-respond-all-window");
    expect(await sendComment(page, form, `To everyone ${stamp(info)}`)).toEqual(
      all,
    );

    await axeClean(page, '[data-testid="kanban-card-detail"]');
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a new card goes to the default recipients, and a reply to whoever asked alone", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const read = await boardRead(page);
    const defaults = shownDefaults(read);

    await page.goto(KANBAN_URL);
    await page.getByTestId("kanban-new-card-open").click();
    const newForm = page.getByTestId("kanban-new-card-form");
    await expect(newForm.getByRole("group", { name: "To" })).toBeVisible();
    expect(await chips(newForm)).toEqual(defaults);
    await axeClean(page, '[data-testid="kanban-new-card"]');
    // "To", then "Details" right over its box; wrapped chips line up with
    // the first chip, never under "To".
    const placed = await newForm.evaluate((form) => {
      const rect = (el: Element | null) => {
        if (el === null) throw new Error("missing");
        return el.getBoundingClientRect();
      };
      const row = form.querySelector("[data-composer-to]");
      const label = [...form.querySelectorAll("label")].find(
        (l) => l.textContent === "Details",
      );
      const box = form.querySelector("textarea");
      const chipLefts = [...form.querySelectorAll("[data-recipient]")]
        .map((c) => rect(c))
        .filter((r, _, all) => r.top > all[0].top + 1)
        .map((r) => r.left);
      const first = rect(form.querySelector("[data-recipient]"));
      return {
        rowAboveLabel: rect(row).bottom <= rect(label ?? null).top + 1,
        labelToBox: Math.round(rect(box).top - rect(label ?? null).bottom),
        wrappedAligned: chipLefts.every((l) => Math.abs(l - first.left) < 1),
      };
    });
    expect(placed.rowAboveLabel).toBe(true);
    expect(placed.labelToBox).toBeLessThanOrEqual(8);
    expect(placed.labelToBox).toBeGreaterThanOrEqual(0);
    expect(placed.wrappedAligned).toBe(true);
    await picture(page, info, "send-6-new-card", newForm);
    const title = `New card ${stamp(info)}`;
    await newForm.getByRole("textbox", { name: "Title" }).fill(title);
    const created = page.waitForRequest(
      (r) => r.method() === "POST" && r.url().endsWith("/card_create"),
    );
    await newForm.getByRole("button", { name: "Create card" }).click();
    // No one picked: the card leaves `to` out, and the core sends to the
    // declared defaults itself.
    expect((await created).postDataJSON()).not.toHaveProperty("to");
    // A default the row hid may have run and ended: the core then names it
    // after the screen's words. With none hidden, the screen's words alone.
    const now = (name: string) => read.aliases?.[name] ?? name;
    const hidden = (read.recipients_default ?? [])
      .map(now)
      .filter((name) => name !== read.person && !defaults.includes(name));
    const made = `Created “${title}”.`;
    await expect(page.getByTestId("kanban-notice")).toHaveText(
      hidden.length === 0
        ? made
        : new RegExp(`^${made.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`),
    );

    // A reply goes to whoever asked, and no default beside them. The asker
    // is a session an agent holds for the whole case: a reply to an asker
    // nobody holds starts from the defaults instead.
    const s = stamp(info);
    const key = `e2e-send-ask-${s}`;
    const asker = `e2e-asker-${s}`;
    // A session connects only on a board that declares how its channel
    // polls; the same cadence as this file's other sessions.
    settingsSet("board.channel", { poll_interval_ms: 200 });
    const askerSession = await connectSession(asker);
    try {
      const card = workWrite("hylla_card_create", {
        card_id: key,
        author: ORCH,
        column: "backlog",
        title: `Ask ${s}`,
        body: "Minted by board-send.spec.ts.",
      }) as { node_id: string };
      workWrite("hylla_question_ask", {
        card_id: key,
        author: asker,
        title: "Ship it?",
        body: "Say yes or no.",
      });
      const detail = await openCard(page, card.node_id);
      const answer = detail.getByTestId("kanban-answer-form");
      const expected = [asker];
      expect(await chips(answer)).toEqual(expected);
      await picture(page, info, "send-7-reply-to", answer);
      await answer.getByRole("textbox").fill("Yes.");
      const replied = page.waitForRequest(
        (r) => r.method() === "POST" && r.url().endsWith("/card_answer"),
      );
      await replyByKeyboard(page, answer);
      expect(((await replied).postDataJSON() as { to: unknown }).to).toEqual(
        expected,
      );
      await savedLineRinged(page, info, detail, "light");

      // Judged in dark too; the board paints its scheme once, as it loads, so
      // dark loads it again, for a second question.
      workWrite("hylla_question_ask", {
        card_id: key,
        author: asker,
        title: "And the notes?",
        body: "Say yes or no.",
      });
      await page.emulateMedia({ colorScheme: "dark" });
      const darkDetail = await openCard(page, card.node_id);
      await expect(page.locator("html")).toHaveClass(/\bdark\b/);
      const darkAnswer = darkDetail.getByTestId("kanban-answer-form");
      await darkAnswer.getByRole("textbox").fill("Yes.");
      await replyByKeyboard(page, darkAnswer);
      await savedLineRinged(page, info, darkDetail, "dark");
    } finally {
      await askerSession.end();
    }
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a comment to a session that ran and ended is refused and says why", async ({
    page,
  }, info) => {
    test.setTimeout(180_000);
    const errors = collectBrowserErrors(page);
    const card = mint(info);
    const gone = `e2e-gone-${stamp(info)}`;
    const said = `Over to you ${stamp(info)}`;
    const participants = async () => (await boardRead(page)).participants ?? [];
    // A session connects only on a board that declares how its channel
    // polls; the same cadence as this file's other sessions.
    settingsSet("board.channel", { poll_interval_ms: 200 });
    const session = await connectSession(gone);
    try {
      workWrite("hylla_card_comment", {
        card_key: card.key,
        author: gone,
        body: said,
      });
      // While it runs the board offers it: the control for what follows.
      await expect.poll(participants, { timeout: 30_000 }).toContain(gone);
    } finally {
      await session.end();
    }
    // It ran and ended: its lock file is there and nobody holds it.
    await expect.poll(participants, { timeout: 30_000 }).not.toContain(gone);

    const detail = await openCard(page, card.id);
    const form = detail.getByTestId("kanban-comment-form");
    await form.getByRole("button", { name: "Add recipient" }).click();
    const menu = page.getByRole("menu");
    await expect(menu).toBeVisible();
    await expect(
      menu.getByRole("menuitemcheckbox", { name: gone }),
    ).toHaveCount(0);
    await page.keyboard.press("Escape");
    await expect(menu).toBeHidden();

    await entry(detail, said)
      .getByRole("button", { name: `Respond to ${gone}` })
      .click();
    await expect(form.getByRole("textbox")).toBeFocused();
    expect(await chips(form)).toEqual([gone]);
    const text = `Are you there ${stamp(info)}`;
    expect(await sendComment(page, form, text)).toEqual([gone]);
    const refused = form.locator('[data-tone="error"]');
    await expect(refused).toBeVisible({ timeout: 30_000 });
    await expect(refused).toContainText("Comment not saved");
    // The desktop's own words for the core's refusal.
    await expect(refused).toContainText(
      `${gone} is not running now, so nothing was sent. Send again when they are back, or pick someone else.`,
    );
    await expect(form.getByRole("textbox")).toHaveValue(text);
    await expect(entry(detail, text)).toHaveCount(0);
    await axeClean(page, '[data-testid="kanban-card-detail"]');
    await picture(page, info, "send-refused-not-running", form);
    // The whole window too: an element shot hides what else is drawn over it.
    await picture(page, info, "send-refused-not-running-window");

    // The one refusal asked for above, and nothing else.
    const refusal =
      /^Failed to load resource: the server responded with a status of 4\d\d/;
    expect(errors.filter((e) => refusal.test(e))).toHaveLength(1);
    const others = errors.filter((e) => !refusal.test(e));
    expect(others, others.join("\n")).toHaveLength(0);
  });

  test("a comment reaches a board-channel session; the card says Delivered, then Received once acknowledged", async ({
    page,
  }, info) => {
    test.setTimeout(180_000);
    const errors = collectBrowserErrors(page);
    const cli = pinnedBinary(HYLLA_CLI);
    // The channel's cadence row: a session watching the board needs it.
    const set = spawnSync(
      cli,
      ["settings", "set", "board.channel", '{"poll_interval_ms":200}'],
      { env: cliEnv(), encoding: "utf8", timeout: 60_000 },
    );
    expect(set.status, set.stderr).toBe(0);

    const { key, id, builder, builtId } = mint(info);
    const detail = await openCard(page, id);
    const form = detail.getByTestId("kanban-comment-form");
    await entryById(detail, builtId)
      .getByRole("button", { name: `Respond to ${builder}` })
      .click();
    const text = `Through the channel ${stamp(info)}`;
    const sentAt = Date.now();
    expect(await sendComment(page, form, text)).toEqual([builder]);
    const mine = entry(detail, text);
    await expect(mine.locator("[data-delivery-state]")).toHaveText(
      [`Not delivered to ${builder}`],
      { timeout: 30_000 },
    );

    // Not yet received: the filter finds the card. Back leads the card's one
    // bar; the search, and its options' fold, open in the board's row.
    await page.getByTestId("kanban-card-back").click();
    await page.getByTestId("kanban-search-open").click();
    await page.getByTestId("kanban-filters-toggle").click();
    await page.getByTestId("kanban-filter-unreceived").click();
    const opener = page.locator(`[data-board-card-id="${id}"]`);
    await expect(opener).toBeAttached();
    await expect(
      page.getByRole("button", { name: "Remove filter Not yet received" }),
    ).toBeVisible();
    await picture(page, info, "send-8-filter-unreceived");

    // The builder's own session, the product's serve, watching the board.
    const serve: ChildProcess = spawn(
      cli,
      ["serve", "--board-channel", builder],
      {
        env: cliEnv(),
        cwd: serveFolder(),
        stdio: ["pipe", "pipe", "pipe"],
      },
    );
    const lines: Record<string, unknown>[] = [];
    let buffered = "";
    serve.stdout?.setEncoding("utf8");
    serve.stdout?.on("data", (chunk: string) => {
      buffered += chunk;
      let nl = buffered.indexOf("\n");
      while (nl >= 0) {
        const line = buffered.slice(0, nl);
        buffered = buffered.slice(nl + 1);
        if (line.startsWith("{")) lines.push(JSON.parse(line));
        nl = buffered.indexOf("\n");
      }
    });
    const write = (msg: unknown) =>
      serve.stdin?.write(`${JSON.stringify(msg)}\n`);
    try {
      write({
        jsonrpc: "2.0",
        id: 1,
        method: "initialize",
        params: {
          protocolVersion: "2025-11-25",
          capabilities: {},
          clientInfo: { name: "board-send-e2e", version: "0.1.0" },
        },
      });
      await expect
        .poll(() => lines.some((l) => l.id === 1), { timeout: 60_000 })
        .toBe(true);
      write({ jsonrpc: "2.0", method: "notifications/initialized" });

      const events = () =>
        lines.filter((l) => l.method === CHANNEL_METHOD) as {
          params: { content: string; meta: Record<string, string> };
        }[];
      await expect
        .poll(() => events().length, { timeout: 60_000 })
        .toBeGreaterThan(0);
      const reached = Date.now();
      info.annotations.push({
        type: "send-to-event-ms",
        description: String(reached - sentAt),
      });
      const event = events()[0];
      expect(event.params.meta.kind).toBe("comment");
      expect(event.params.meta.card_id).toBe(key);
      expect(event.params.meta.to).toBe(builder);
      expect(event.params.content).toContain(text);
      const itemId = event.params.meta.item_id;

      await opener.click();
      await expect(mine.locator("[data-delivery-state]")).toHaveText(
        [`Delivered to ${builder}`],
        { timeout: 30_000 },
      );
      await picture(page, info, "send-9-delivered", mine);

      write({
        jsonrpc: "2.0",
        id: 2,
        method: "tools/call",
        params: {
          name: "hylla_card_ack",
          arguments: { card_key: key, item_id: itemId },
        },
      });
      await expect
        .poll(() => lines.some((l) => l.id === 2), { timeout: 60_000 })
        .toBe(true);
      const ack = lines.find((l) => l.id === 2) as { error?: unknown };
      expect(ack.error, JSON.stringify(ack)).toBeUndefined();
      await expect(mine.locator("[data-delivery-state]")).toHaveText(
        [`Received by ${builder}`],
        { timeout: 30_000 },
      );
      // The times, on request.
      await mine.getByRole("button", { name: /^Show delivery times/ }).click();
      // Sent, delivered and received; the comment's own written time is not one.
      await expect(mine.getByTestId("delivery").locator("time")).toHaveCount(3);
      await axeClean(page, '[data-testid="kanban-card-detail"]');
      await picture(page, info, "send-10-received", mine);
      // Exactly one event for the one comment: nothing else was addressed here.
      expect(events()).toHaveLength(1);
    } finally {
      serve.stdin?.end();
      serve.kill();
    }

    // Received: the filter no longer finds it.
    await page.getByTestId("kanban-card-back").click();
    await expect(opener).toHaveCount(0, { timeout: 30_000 });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a session that connects is offered in the picker once, stays while connected, and can be taken off the list once it ends (card 28e9f4e5 item 1)", async ({
    page,
  }, info) => {
    test.setTimeout(180_000);
    const errors = collectBrowserErrors(page);
    const cli = pinnedBinary(HYLLA_CLI);
    const set = spawnSync(
      cli,
      ["settings", "set", "board.channel", '{"poll_interval_ms":200}'],
      { env: cliEnv(), encoding: "utf8", timeout: 60_000 },
    );
    expect(set.status, set.stderr).toBe(0);
    const session = `e2e-session-${stamp(info)}`;
    const serve: ChildProcess = spawn(
      cli,
      ["serve", "--board-channel", session],
      {
        env: cliEnv(),
        cwd: serveFolder(),
        stdio: ["pipe", "pipe", "pipe"],
      },
    );
    const ended = new Promise<void>((resolve) =>
      serve.once("exit", () => resolve()),
    );
    let out = "";
    serve.stdout?.setEncoding("utf8");
    serve.stdout?.on("data", (chunk: string) => {
      out += chunk;
    });
    const form = page.getByTestId("kanban-new-card-form");
    /** The "Add" list, then the one entry the sessions wait behind. */
    const openSessions = async () => {
      // A list still closing takes the next press as its own.
      await expect(page.getByRole("menu")).toHaveCount(0);
      await form.getByRole("button", { name: "Add recipient" }).click();
      await page
        .getByRole("menu")
        .getByRole("menuitem", { name: "Take a session off the list" })
        .click();
      const item = page.getByRole("menuitem", {
        name: `Take ${session} off the list`,
      });
      await expect(item).toBeVisible();
      return item;
    };
    const removal = () =>
      page.waitForResponse(
        (r) =>
          r.request().method() === "POST" &&
          r.url().endsWith("/board_session_remove"),
      );
    try {
      await page.goto(KANBAN_URL);
      await page.getByTestId("kanban-new-card-open").click();
      await form.getByRole("button", { name: "Add recipient" }).click();
      await expect(
        page.getByRole("menu").getByRole("menuitemcheckbox", { name: session }),
      ).toHaveCount(0);
      await page.keyboard.press("Escape");
      serve.stdin?.write(
        `${JSON.stringify({
          jsonrpc: "2.0",
          id: 1,
          method: "initialize",
          params: {
            protocolVersion: "2025-11-25",
            capabilities: {},
            clientInfo: { name: "board-picker-e2e", version: "0.1.0" },
          },
        })}\n`,
      );
      await expect
        .poll(() => out.includes('"id":1'), { timeout: 60_000 })
        .toBe(true);
      await expect
        .poll(async () => (await boardRead(page)) as { sessions?: string[] })
        .toMatchObject({ sessions: expect.arrayContaining([session]) });

      await form.getByRole("button", { name: "Add recipient" }).click();
      const menu = page.getByRole("menu");
      await expect(
        menu.getByRole("menuitemcheckbox", { name: session }),
      ).toBeVisible();
      // Listed once: removing waits behind one entry, so the list never
      // doubles as sessions grow.
      await expect(menu.getByText(session, { exact: true })).toHaveCount(1);
      await page.keyboard.press("Escape");

      // While it is connected it stays, and the person is told why.
      const live = await openSessions();
      await axeClean(page, '[role="menu"]');
      await picture(page, info, "picker-1-session-offered");
      const refused = removal();
      await live.click();
      expect((await refused).status()).toBe(409);
      const said = form.getByTestId("composer-session-said");
      await expect(said).toHaveAttribute("role", "alert");
      // The desktop's own words, first: never a status code or a path.
      await expect(said).toHaveText(
        `${session} is connected now, so it stays on the list. Close that session first.`,
      );
      await picture(page, info, "picker-2-session-connected", form);
      expect(
        ((await boardRead(page)) as { sessions?: string[] }).sessions ?? [],
      ).toContain(session);

      // Once it has ended, it comes off.
      serve.stdin?.end();
      serve.kill();
      await ended;
      const gone = await openSessions();
      const removed = removal();
      await gone.click();
      expect((await removed).request().postDataJSON()).toEqual({
        name: session,
      });
      await expect(said).toHaveText(
        `Took ${session} off the list. It comes back when it connects again.`,
      );
      await expect(said).toHaveAttribute("role", "status");
      await picture(page, info, "picker-3-session-removed", form);
      const expectRemoved = async () => {
        const { sessions } = (await boardRead(page)) as { sessions?: string[] };
        expect(Array.isArray(sessions)).toBe(true);
        expect(sessions).not.toContain(session);
        await form.getByRole("button", { name: "Add recipient" }).click();
        const menu = page.getByRole("menu");
        await expect(menu).toBeVisible();
        const manage = menu.getByRole("menuitem", {
          name: "Take a session off the list",
        });
        if (await manage.count()) {
          await manage.click();
          await expect(
            menu.getByRole("menuitem", { name: "Back to who gets this" }),
          ).toBeVisible();
          await expect(
            menu.getByRole("menuitem", {
              name: `Take ${session} off the list`,
              exact: true,
            }),
          ).toHaveCount(0);
        }
        await page.keyboard.press("Escape");
        await expect(menu).toHaveCount(0);
      };
      await expectRemoved();
      await page.reload();
      await page.getByTestId("kanban-new-card-open").click();
      await expectRemoved();
    } finally {
      serve.stdin?.end();
      serve.kill();
    }
    // The one refusal asked for above, and nothing else.
    const refusal =
      "Failed to load resource: the server responded with a status of 409 (Conflict)";
    expect(errors.filter((e) => e === refusal)).toHaveLength(1);
    const others = errors.filter((e) => e !== refusal);
    expect(others, others.join("\n")).toHaveLength(0);
  });

  /**
   * Careless use: the list mashed open and shut, a session taken off
   * from a list already out of date, the page reloaded, and the session
   * connecting again. Nothing breaks, the stale press says plainly what
   * happened, and the session is back once it connects.
   */
  test("the session list survives careless use: mashing, a stale list, a reload and a reconnect (card 28e9f4e5 item 1)", async ({
    page,
  }, info) => {
    test.setTimeout(240_000);
    const errors = collectBrowserErrors(page);
    const cli = pinnedBinary(HYLLA_CLI);
    const set = spawnSync(
      cli,
      ["settings", "set", "board.channel", '{"poll_interval_ms":200}'],
      { env: cliEnv(), encoding: "utf8", timeout: 60_000 },
    );
    expect(set.status, set.stderr).toBe(0);
    const session = `e2e-careless-${stamp(info)}`;
    /**
     * One session under `session`, started and asked to start, then ended
     * once `connected` has run.
     */
    const connectOnce = async (
      connected?: () => Promise<void>,
    ): Promise<void> => {
      const serve = spawn(cli, ["serve", "--board-channel", session], {
        env: cliEnv(),
        cwd: serveFolder(),
        stdio: ["pipe", "pipe", "pipe"],
      });
      const ended = new Promise<void>((resolve) =>
        serve.once("exit", () => resolve()),
      );
      let out = "";
      serve.stdout?.setEncoding("utf8");
      serve.stdout?.on("data", (chunk: string) => {
        out += chunk;
      });
      try {
        serve.stdin?.write(
          `${JSON.stringify({
            jsonrpc: "2.0",
            id: 1,
            method: "initialize",
            params: {
              protocolVersion: "2025-11-25",
              capabilities: {},
              clientInfo: { name: "board-careless-e2e", version: "0.1.0" },
            },
          })}\n`,
        );
        await expect
          .poll(() => out.includes('"id":1'), { timeout: 60_000 })
          .toBe(true);
        await connected?.();
      } finally {
        serve.stdin?.end();
        serve.kill();
        await ended;
      }
    };
    const listed = async () =>
      ((await boardRead(page)) as { sessions?: string[] }).sessions ?? [];

    await connectOnce();
    await expect.poll(listed).toContain(session);
    await page.goto(KANBAN_URL);
    await page.getByTestId("kanban-new-card-open").click();
    const form = page.getByTestId("kanban-new-card-form");
    const add = form.getByRole("button", { name: "Add recipient" });

    // Mashed open and shut, by keyboard and pointer, as fast as each list
    // opens: an Escape with no list open would close the new card itself.
    for (let i = 0; i < 8; i++) {
      await add.focus();
      await page.keyboard.press(i % 2 === 0 ? "Enter" : "Space");
      await expect(page.getByRole("menu")).toHaveCount(1);
      await page.keyboard.press("Escape");
      await expect(page.getByRole("menu")).toHaveCount(0);
    }
    // A double press opens and shuts it again, every time.
    for (let i = 0; i < 4; i++) await add.dblclick();
    await expect(page.getByRole("menu")).toHaveCount(0);
    await expect(form).toBeVisible();

    // This run keeps the list stale until its own removal refreshes it.
    const sync = await page.request.get(`${BACKEND_URL}/board_sync_settings`);
    expect(sync.ok(), `GET /board_sync_settings → ${sync.status()}`).toBe(true);
    expect(
      ((await sync.json()) as { mark_poll_ms: number }).mark_poll_ms,
    ).toBeGreaterThan(info.timeout);
    // The list is open on the session; behind it, the session is taken off.
    await add.click();
    expect(await listed()).toContain(session);
    await expect(
      page.getByRole("menuitemcheckbox", { name: session, exact: true }),
    ).toHaveCount(0);
    await page
      .getByRole("menu")
      .getByRole("menuitem", { name: "Take a session off the list" })
      .click();
    const stale = page.getByRole("menuitem", {
      name: `Take ${session} off the list`,
    });
    await expect(stale).toBeVisible();
    const behind = await page.request.post(
      `${BACKEND_URL}/board_session_remove`,
      { data: { name: session } },
    );
    expect(behind.ok(), `${behind.status()}`).toBe(true);
    await stale.click();
    const said = form.getByTestId("composer-session-said");
    await expect(said).toHaveAttribute("role", "alert");
    await expect(said).toHaveText(
      `No session called ${session} is on the list now. It may have been taken off already.`,
    );
    await picture(page, info, "careless-1-stale-list", form);
    // The screen read the board again, so the list is true now.
    await add.click();
    await expect(
      page.getByRole("menu").getByRole("menuitemcheckbox", { name: session }),
    ).toHaveCount(0, { timeout: 30_000 });
    // The session ended before this, so the menu hides it either way; the
    // board's own list tells the removal from an ended hold.
    expect(await listed()).not.toContain(session);
    await page.keyboard.press("Escape");

    // A reload keeps the board readable, and a session that connects again
    // is on the list again while it is connected: the list offers only the
    // names an agent holds now.
    await connectOnce(async () => {
      await expect.poll(listed).toContain(session);
      await page.reload();
      await page.getByTestId("kanban-new-card-open").click();
      await add.click();
      await expect(
        page.getByRole("menu").getByRole("menuitemcheckbox", { name: session }),
      ).toBeVisible({ timeout: 30_000 });
      await axeClean(page, '[role="menu"]');
      await picture(page, info, "careless-2-back-after-reconnect");
      await page.keyboard.press("Escape");
    });

    // The menu opens while the name is unheld. Removal must consult the
    // current holder, not the ownership state when that menu opened.
    await page.reload();
    await page.getByTestId("kanban-new-card-open").click();
    await add.click();
    await expect(
      page.getByRole("menuitemcheckbox", { name: session, exact: true }),
    ).toHaveCount(0);
    await page
      .getByRole("menuitem", { name: "Take a session off the list" })
      .click();
    const take = page.getByRole("menuitem", {
      name: `Take ${session} off the list`,
    });
    await expect(take).toBeVisible();
    await connectOnce(async () => {
      const response = page.waitForResponse(
        (r) =>
          r.request().method() === "POST" &&
          r.url().endsWith("/board_session_remove"),
      );
      await take.click();
      expect((await response).status()).toBe(409);
      await expect(said).toContainText("is connected now");
      expect(await listed()).toContain(session);
    });
    const conflict =
      "Failed to load resource: the server responded with a status of 409 (Conflict)";
    expect(errors.filter((e) => e === conflict)).toHaveLength(1);
    const refusal =
      "Failed to load resource: the server responded with a status of 404 (Not Found)";
    expect(errors.filter((e) => e === refusal)).toHaveLength(1);
    const others = errors.filter((e) => e !== refusal && e !== conflict);
    expect(others, others.join("\n")).toHaveLength(0);
  });
});
