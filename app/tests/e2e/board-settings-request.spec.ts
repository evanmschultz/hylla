import { mkdirSync, rmSync } from "node:fs";
import path from "node:path";
import { transitionsDone } from "./a11y-ipc";
import { AxeBuilder, WCAG_TAGS } from "./a11y-scan";
import { BACKEND_URL } from "./backend";
import { boardTile } from "./board-tile";
import {
  openPinnedBox,
  type RecipientWordsSight,
  recipientWordsSight,
} from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import {
  fakeKeyboard,
  mountPhoneHandling,
  showKeyboard,
} from "./fake-keyboard";
import { pressTab } from "./focus-tab";
import { expect, type Locator, type Page, test } from "./protocol-capture";
import {
  type ConnectedSession,
  connectSession,
  settingsSet,
  workResults,
  workWrite,
  workWrites,
} from "./work-writes";

/**
 * A settings change an agent asks for, decided on the board against the LIVE
 * devserver. The request is made the way an orchestrator
 * makes it, through the product's own `hylla serve`, and changes nothing.
 * The person reads the setting by the Settings window's own name, from and
 * to; Deny with a reason applies nothing, Approve applies it; both are
 * reached and pressed by keyboard alone, and nothing offers to approve such
 * changes for good.
 *
 * ISOLATION: settings.db is shared across parallel specs. This one changes
 * "Sessions listed for" alone, which no other spec writes, holds it against
 * its own runs in the other projects, and puts back what it found.
 */

const KANBAN_URL = "/kanban.html";

/** The window's "Sessions listed for" now, `null` when none is declared. */
async function shownDays(page: Page): Promise<number | null> {
  const res = await page.request.get(`${BACKEND_URL}/board_sessions`);
  expect(res.ok()).toBe(true);
  const body = (await res.json()) as {
    sessions: { shown_days: number } | null;
  };
  return body.sessions?.shown_days ?? null;
}

interface Asked {
  cardNode: string;
}

/** The card `id` as the desktop reads it. */
async function cardOf(
  page: Page,
  id: string,
): Promise<{ column: string; body: string } | null> {
  const res = await page.request.get(
    `${BACKEND_URL}/kanban_card?id=${encodeURIComponent(id)}`,
  );
  expect(res.ok()).toBe(true);
  const body = (await res.json()) as {
    free_card: { column: string; body: string } | null;
  };
  return body.free_card ?? null;
}

/** The column the card `id` is in, as the desktop reads it. */
async function columnOf(page: Page, id: string): Promise<string | null> {
  return (await cardOf(page, id))?.column ?? null;
}

/** The card `id`'s body, as the desktop reads it. */
async function bodyOf(page: Page, id: string): Promise<string | null> {
  return (await cardOf(page, id))?.body ?? null;
}

/** The name the serve's client gives, which the board knows it by. */
const ASKER = "hylla-e2e-work-writes";

/** Asks, as an orchestrator does, for "Sessions listed for" to be `days`. */
function askForDays(days: number): Asked {
  const [result] = workResults([
    ["hylla_settings_board_sessions_set", { shown_days: days }],
  ]);
  const text = result?.content?.[0]?.text ?? "";
  const body = JSON.parse(text) as {
    status: string;
    applied: boolean;
    card_node_id: string;
  };
  expect(body.status, text).toBe("waiting_for_approval");
  expect(body.applied).toBe(false);
  return { cardNode: body.card_node_id };
}

async function openRequest(page: Page, asked: Asked) {
  await page.goto(KANBAN_URL);
  const opener = await boardTile(page, asked.cardNode);
  await expect(opener).toBeAttached({ timeout: 30_000 });
  // The card's title names the setting as the Settings window does.
  await expect(opener).toContainText("Change setting: Sessions listed for");
  await opener.scrollIntoViewIfNeeded();
  await opener.click();
  const detail = page.getByTestId("kanban-card-detail");
  await expect(detail.getByTestId("kanban-settings-request")).toBeVisible();
  await openPinnedBox(detail);
  return detail;
}

/** Whether focus on `el` is drawn: an outline or a ring a person can see. */
function focusDrawn(el: Locator): Promise<boolean> {
  return el.evaluate((node) => {
    const s = getComputedStyle(node);
    const outline =
      s.outlineStyle !== "none" && Number.parseFloat(s.outlineWidth) > 0;
    const ring = s.boxShadow !== "" && s.boxShadow !== "none";
    return outline || ring;
  });
}

/**
 * One project at a time holds the setting: an approval in one would make
 * another's request stale, which the product rightly refuses. A directory is
 * made or not in one step, so it is the lock; it sits beside the shared
 * `work.db`, which every project's devserver run serves.
 */
function settingLock(): string {
  const workDb = process.env.HYLLA_WORK_DB;
  if (workDb === undefined || workDb === "")
    throw new Error("HYLLA_WORK_DB is unset: run through playwright.config.ts");
  return path.join(path.dirname(workDb), "board-sessions-request.lock");
}

async function holdSetting(): Promise<void> {
  const lock = settingLock();
  await expect
    .poll(
      () => {
        try {
          mkdirSync(lock);
          return true;
        } catch {
          return false;
        }
      },
      { timeout: 150_000, intervals: [250] },
    )
    .toBe(true);
}

async function checkDeliveryNames(detail: Locator): Promise<void> {
  const rows = detail.getByTestId("delivery").locator("[data-delivery-state]");
  const measure = async (row: Locator) => {
    const parent = await row.evaluate((el) => {
      const folds: string[] = [];
      for (let p = el.parentElement; p; p = p.parentElement) {
        if (p.hidden) folds.unshift(p.id);
      }
      return {
        summary: el.parentElement?.id,
        state: el.getAttribute("data-delivery-state"),
        entry: el.closest("[data-entry-id]")?.getAttribute("data-entry-id"),
        folds,
      };
    });
    const names = await Promise.all(
      (await row.locator("[data-delivery-first]").all()).map(async (name) => ({
        name: await name.textContent(),
        box: await name.boundingBox(),
      })),
    );
    return { parent, names };
  };
  await expect(rows.first()).toBeAttached();
  const original = await Promise.all((await rows.all()).map(measure));
  const evidence = JSON.stringify(original);
  for (const match of original) {
    if (match.names.some(({ box }) => box === null || box.width <= 8)) {
      console.log("delivery name before expansion:", JSON.stringify(match));
    }
  }
  expect(
    original.some(({ parent }) => parent.folds.length === 0),
    evidence,
  ).toBe(true);
  for (const match of original) {
    const opened: Locator[] = [];
    try {
      for (const id of match.parent.folds) {
        const toggle = detail.locator(
          `button[aria-controls=${JSON.stringify(id)}]`,
        );
        await expect(toggle, evidence).toHaveAttribute(
          "aria-expanded",
          "false",
        );
        await toggle.click();
        opened.push(toggle);
        await expect(toggle, evidence).toHaveAttribute("aria-expanded", "true");
      }
      const { summary, state } = match.parent;
      const shown = opened.length
        ? await measure(
            detail.locator(
              `[id=${JSON.stringify(summary)}] > [data-delivery-state=${JSON.stringify(state)}]`,
            ),
          )
        : match;
      const said = `${evidence}; displayed: ${JSON.stringify(shown)}`;
      expect.soft(shown.names, said).toHaveLength(1);
      for (const { name, box } of shown.names) {
        expect.soft(name?.trim(), said).toBeTruthy();
        expect.soft(box !== null && box.width > 8, said).toBe(true);
      }
    } finally {
      for (const toggle of opened.reverse()) {
        await toggle.click();
        await expect(toggle, evidence).toHaveAttribute(
          "aria-expanded",
          "false",
        );
      }
    }
  }
}

test.describe("a settings request on the board (live devserver)", () => {
  let found: number | null = null;
  /** The sessions a case holds, ended once it is over, passed or not. */
  const held: ConnectedSession[] = [];

  /**
   * Holds each of `names` as a live session for the rest of the case: the
   * pickers offer only the names an agent holds now. The setting's lock
   * keeps one case of this group running at a time.
   */
  async function hold(names: readonly string[]): Promise<void> {
    // A session connects only on a board that declares how its channel polls.
    settingsSet("board.channel", { poll_interval_ms: 200 });
    for (const name of names) held.push(await connectSession(name));
  }

  test.beforeEach(async ({ page }) => {
    test.setTimeout(240_000);
    await holdSetting();
    found = await shownDays(page);
  });

  test.afterEach(async ({ page }) => {
    await Promise.all(held.splice(0).map((s) => s.end()));
    try {
      if (found !== null)
        await page.request.post(`${BACKEND_URL}/board_sessions_set`, {
          data: { shown_days: found },
        });
    } finally {
      rmSync(settingLock(), { recursive: true, force: true });
    }
  });

  test("shows the setting by name, denies by keyboard with a reason, and approves", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const project = testInfo.project.name;
    const before = found;
    // A value no run leaves behind, so its words are this test's own.
    const days = 40 + (Date.now() % 50);
    // The asker is held as a live session, so the denial starts addressed to
    // it: a reply to an asker nobody holds starts from the defaults instead.
    await hold([ASKER]);

    // Deny, with the reason, by keyboard alone.
    const denied = askForDays(days);
    expect(await shownDays(page), "asking changed nothing").toBe(before);
    const detail = await openRequest(page, denied);
    const request = detail.getByTestId("kanban-settings-request");
    const line = request.locator("[data-setting-change]");
    await expect(line).toHaveCount(1);
    await expect(line.locator("[data-setting-name]")).toHaveText(
      "Sessions listed for",
    );
    await expect(line.locator("[data-setting-where]")).toHaveText(
      "Settings › Board",
    );
    await expect(line.locator("[data-setting-from]")).toHaveText(
      before === null
        ? "not set"
        : `${before} ${before === 1 ? "day" : "days"}`,
    );
    await expect(line.locator("[data-setting-to]")).toHaveText(`${days} days`);
    await expect(request).not.toContainText("board.sessions");
    await expect(request).not.toContainText("value.");
    await expect(detail.getByText(/always allow|don.t ask again/i)).toHaveCount(
      0,
    );
    // Whoever asks is named one way: Made by, asked by and the card's words.
    await expect(detail).toContainText(`Made by ${ASKER}`);
    await expect(detail).toContainText(`asked by ${ASKER}`);
    await expect(detail).toContainText(`${ASKER} asks to change settings.`);
    const waiting = await columnOf(page, denied.cardNode);

    // Each mode is opened in, not switched to, so the scan judges the
    // palette the page drew for it; the page's own background says which.
    for (const scheme of ["dark", "light"] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await openRequest(page, denied);
      const lightness = await page.evaluate(() => {
        const rgb = getComputedStyle(document.body).backgroundColor.match(
          /\d+(\.\d+)?/g,
        );
        return rgb === null
          ? -1
          : (Number(rgb[0]) + Number(rgb[1]) + Number(rgb[2])) / 3;
      });
      if (scheme === "dark")
        expect(lightness, "dark is drawn dark").toBeLessThan(80);
      else expect(lightness, "light is drawn light").toBeGreaterThan(170);
      await page.screenshot({
        path: testInfo.outputPath(`settings-request-${scheme}-${project}.png`),
      });
      const scanned = await new AxeBuilder({ page })
        .include('[data-testid="kanban-card-detail"]')
        .withTags([...WCAG_TAGS])
        .analyze();
      expect(
        scanned.violations.map((v) => `${v.id}: ${v.nodes.length}`),
        `${scheme}: the open request passes WCAG A/AA`,
      ).toEqual([]);
    }

    const form = detail.getByTestId("kanban-answer-form");
    const reason = form.getByRole("textbox");
    const deny = form.getByRole("button", { name: "Deny", exact: true });
    const approve = form.getByRole("button", { name: "Approve", exact: true });
    await reason.focus();
    await page.keyboard.type("Keep the list short.");
    // The reason, then the two answers, in reading order, each drawn focused.
    const order: string[] = [];
    for (let i = 0; i < 2; i += 1) {
      await pressTab(page);
      const name = await page.evaluate(
        () => document.activeElement?.textContent?.trim() ?? "",
      );
      order.push(name);
      const focused = name === "Deny" ? deny : approve;
      await expect(focused).toBeFocused();
      expect(await focusDrawn(focused), `${name} shows its focus`).toBe(true);
    }
    expect(order.sort()).toEqual(["Approve", "Deny"]);
    await deny.focus();
    await page.keyboard.press("Enter");
    await expect(detail.getByRole("status")).toContainText(
      "Denied: nothing changed.",
    );
    await expect(detail).toContainText("Keep the list short.");
    expect(await shownDays(page), "a denial applied nothing").toBe(before);
    // Decided, it says what was asked, no longer what would happen.
    await expect(request).toContainText("Asked to change 1 setting.");
    await expect(request).not.toContainText("would change");
    // Every delivery line names someone at this width, never "Not delivered
    // to" and nothing after it.
    await checkDeliveryNames(detail);
    // The denial went to the asker, by the same name.
    await expect(
      detail.locator(`[data-delivery-names*='"${ASKER}"']`).first(),
    ).toBeAttached();
    // Decided, it waits on the person no more.
    await expect.poll(() => columnOf(page, denied.cardNode)).not.toBe(waiting);
    // The card says what was decided, not the ask.
    expect(await bodyOf(page, denied.cardNode)).toBe(
      "Denied: nothing changed.",
    );
    await page.screenshot({
      path: testInfo.outputPath(`settings-request-denied-${project}.png`),
    });

    // Approve, by keyboard alone.
    const approved = askForDays(days);
    const again = await openRequest(page, approved);
    const yes = again
      .getByTestId("kanban-answer-form")
      .getByRole("button", { name: "Approve", exact: true });
    await yes.focus();
    await page.keyboard.press("Enter");
    await expect(again.getByRole("status")).toContainText(
      "Approved: 1 change applied.",
    );
    await expect.poll(() => shownDays(page)).toBe(days);
    await expect
      .poll(() => columnOf(page, approved.cardNode))
      .toBe(await columnOf(page, denied.cardNode));
    expect(await bodyOf(page, approved.cardNode)).toBe(
      "Approved: 1 change applied.",
    );
    await page.screenshot({
      path: testInfo.outputPath(`settings-request-approved-${project}.png`),
    });

    // Nothing the status line draws, its focus ring included, covers the
    // "Every change" heading, even scrolled to the very top of the thread:
    // at this project's width and at 320 px.
    const viewport = page.viewportSize();
    for (const width of [viewport?.width ?? 1280, 320]) {
      await page.setViewportSize({
        width,
        height: viewport?.height ?? 800,
      });
      const heading = again
        .getByTestId("kanban-settings-changes")
        .getByText(/^Every change \(\d+\)$/);
      await expect(heading).toBeVisible();
      const seen = await heading.evaluate((el) => {
        const body = el.closest(
          '[data-testid="kanban-card-body"]',
        ) as HTMLElement;
        const status = document.querySelector(
          '[data-testid="kanban-answer-status"]',
        ) as HTMLElement;
        body.scrollTop +=
          el.getBoundingClientRect().top - body.getBoundingClientRect().top;
        const s = getComputedStyle(status);
        const ring =
          s.outlineStyle === "none"
            ? 0
            : Math.max(
                0,
                Number.parseFloat(s.outlineWidth) +
                  Number.parseFloat(s.outlineOffset),
              );
        const box = el.getBoundingClientRect();
        // The heading itself, or the fold's own press area laid over its
        // bar, and nothing drawn over either.
        const hits = (x: number, y: number) => {
          const at = document.elementFromPoint(x, y);
          if (at === null) return false;
          if (at === el || el.contains(at)) return true;
          return (
            at.tagName === "BUTTON" &&
            at.getAttribute("aria-expanded") !== null &&
            (at.parentElement?.contains(el) ?? false)
          );
        };
        return {
          statusFocused: document.activeElement === status,
          statusDrawnBottom: status.getBoundingClientRect().bottom + ring,
          bodyTop: body.getBoundingClientRect().top,
          headingTop: box.top,
          topLeft: hits(box.left + 2, box.top + 2),
          centre: hits(box.left + box.width / 2, box.top + box.height / 2),
        };
      });
      const said = JSON.stringify({ width, ...seen });
      expect(seen.statusDrawnBottom, said).toBeLessThanOrEqual(seen.bodyTop);
      expect(seen.headingTop, said).toBeGreaterThanOrEqual(seen.bodyTop - 1);
      expect(seen.topLeft, said).toBe(true);
      expect(seen.centre, said).toBe(true);
      await page.screenshot({
        path: testInfo.outputPath(
          `settings-request-heading-${width}-${project}.png`,
        ),
      });
    }

    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  /**
   * Every recipient stays whole with the keyboard up and down. A real,
   * unbroken name forces wrapping instead of letting a short-name case pass.
   */
  test("the answer box's folded To shows whole names that wrap, keyboard up and down", async ({
    page,
  }, testInfo) => {
    test.skip(
      /1280x800/.test(testInfo.project.name),
      "the keyboard's line is judged at the phone and tablet sizes",
    );
    const project = testInfo.project.name;
    // builder and the long name are held as live sessions, so the board
    // offers them as recipients. Each name is this case's own, so no other
    // spec's session takes it; builder's stays as long as `builder`.
    const own = Date.now().toString(36).slice(-5);
    const builder = `bu${own}`;
    const longName = `${"wholeunbrokendispatchrecipient".repeat(5)}${own}`;
    await hold([builder, longName]);
    const asked = askForDays(40 + (Date.now() % 50));
    const cardKey = asked.cardNode.split("/").pop() ?? asked.cardNode;
    workWrites(
      [
        [
          "hylla_card_comment",
          { card_id: cardKey, agent_id: builder, body: "Asked." },
        ],
      ],
      { cardKey, agentId: builder },
    );
    workWrites(
      [
        [
          "hylla_card_comment",
          {
            card_id: cardKey,
            agent_id: longName,
            body: "A long recipient is available.",
          },
        ],
      ],
      { cardKey, agentId: longName },
    );
    const errors = collectBrowserErrors(page);
    await page.addInitScript(fakeKeyboard);
    // A width settled a frame late reaches the page as a window error alone.
    await page.addInitScript(() => {
      const w = window as unknown as { __loops: string[] };
      w.__loops = [];
      window.addEventListener("error", (e) => {
        if (/ResizeObserver loop/.test(e.message)) w.__loops.push(e.message);
      });
    });
    const seen: Record<string, Room> = {};
    // Each mode is opened in, not switched to, as the request's own scan.
    for (const scheme of ["light", "dark"] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      Object.assign(
        seen,
        await answerToRoom(
          page,
          asked,
          scheme,
          testInfo.outputPath("."),
          builder,
          longName,
        ),
      );
      expect(
        await page.evaluate(
          () => (window as unknown as { __loops: string[] }).__loops,
        ),
        `${scheme}: no width settled a frame late`,
      ).toEqual([]);
    }
    for (const [at, r] of Object.entries(seen)) {
      const said = `${project} ${at}: ${JSON.stringify(r)}`;
      expect.soft(r.whole, said).toBe(true);
      expect.soft(r.ellipsis, said).toBe(false);
      expect.soft(r.lines, said).toBeGreaterThan(1);
    }
    // Seen with the keyboard up in both modes; down, where the line shows.
    testInfo.annotations.push({
      type: "measured",
      description: JSON.stringify(seen),
    });
    expect(Object.keys(seen)).toEqual(
      expect.arrayContaining(["light-up", "dark-up"]),
    );
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});

type Room = RecipientWordsSight;

/**
 * Opens the request on a phone, picks builder first and the rest after with
 * the keyboard down, then reads the folded "To" on the Reason line with the
 * keyboard up, and down where it shows there, each kept as a picture.
 */
async function answerToRoom(
  page: Page,
  asked: Asked,
  scheme: "light" | "dark",
  outDir: string,
  builder: string,
  longName: string,
): Promise<Record<string, Room>> {
  const detail = await openRequest(page, asked);
  await mountPhoneHandling(page);
  const lightness = await page.evaluate(() => {
    const rgb = getComputedStyle(document.body).backgroundColor.match(
      /\d+(\.\d+)?/g,
    );
    return rgb === null
      ? -1
      : (Number(rgb[0]) + Number(rgb[1]) + Number(rgb[2])) / 3;
  });
  if (scheme === "dark") expect(lightness, "drawn dark").toBeLessThan(80);
  else expect(lightness, "drawn light").toBeGreaterThan(170);
  const form = detail.getByTestId("kanban-answer-form");
  const reason = form.getByRole("textbox");

  // builder first, then the rest, picked with the keyboard down from
  // whichever way "To" is drawn now.
  const opener = form
    .locator(
      '[data-testid="composer-to-add"], [data-testid="composer-to-line"], [data-testid="composer-to-folded"]',
    )
    .filter({ visible: true })
    .first();
  const menu = page.getByRole("menu");
  // At a phone's width a pick can swap the row between its chips and its
  // folded button, which shuts the list: it is opened again for each pick.
  const tick = async (name: string) => {
    if ((await menu.count()) === 0) {
      await transitionsDone(page);
      await opener.click();
    }
    await menu
      .getByRole("menuitemcheckbox", { name, exact: true })
      .click({ timeout: 15_000 });
  };
  const before = JSON.parse(
    (await form
      .locator("[data-recipients]")
      .first()
      .getAttribute("data-recipients")) ?? "[]",
  ) as string[];
  const rest = before.filter((n) => n !== builder);
  if (rest.length === 0) rest.push(ASKER);
  if (!rest.includes(longName)) rest.push(longName);
  for (const name of before) await tick(name);
  await tick(builder);
  for (const name of rest) await tick(name);
  if ((await menu.count()) > 0) await page.keyboard.press("Escape");
  await expect(menu).toHaveCount(0);
  await expect(form.locator("[data-recipients]").first()).toHaveAttribute(
    "data-recipients",
    JSON.stringify([builder, ...rest]),
  );

  const line = form.getByTestId("composer-to-line");
  const expectedWords = `To ${[builder, ...rest].slice(0, -1).join(", ")} and ${rest.at(-1)}`;
  const room = async () => {
    await expect(line.locator("[data-composer-to-words]")).toHaveText(
      expectedWords,
    );
    return recipientWordsSight(line);
  };

  const seen: Record<string, Room> = {};
  await reason.click();
  await showKeyboard(page, 300);
  await expect(line).toBeVisible();
  await expect(line.locator("[data-composer-to-words]")).toHaveText(
    expectedWords,
  );
  await transitionsDone(page);
  seen[`${scheme}-up`] = await room();
  await line.screenshot({
    path: path.join(outDir, `answer-to-${scheme}-up.png`),
  });
  await page.screenshot({ path: path.join(outDir, `answer-${scheme}-up.png`) });
  await showKeyboard(page, 0);
  await reason.blur();
  if (await line.isVisible()) {
    await transitionsDone(page);
    seen[`${scheme}-down`] = await room();
    await line.screenshot({
      path: path.join(outDir, `answer-to-${scheme}-down.png`),
    });
  }
  return seen;
}

test.describe("a delivery line in a narrow window (live devserver)", () => {
  test("names a 40-character recipient readably at 320 px wide", async ({
    page,
  }, testInfo) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const s = `${Date.now().toString(36)}${testInfo.workerIndex}${testInfo.retry}`;
    const key = `e2e-narrow-${s}`;
    // Exactly 40 characters, as a long agent name is.
    const long = `e2e-builder-with-a-long-name-${s}`
      .padEnd(40, "x")
      .slice(0, 40);
    expect(long).toHaveLength(40);
    const other = `e2e-r-${s}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: "e2e-orchestrator",
      column: "backlog",
      title: `Narrow delivery ${s}`,
      body: "Minted by board-settings-request.spec.ts.",
    }) as { node_id: string };
    // Each writes once, so the board knows them by name.
    for (const agentId of [long, other]) {
      workWrites(
        [
          [
            "hylla_card_comment",
            { card_id: key, agent_id: agentId, body: `Hello from ${agentId}.` },
          ],
        ],
        { cardKey: key, agentId },
      );
    }
    const text = `To you both ${s}`;
    const posted = await page.request.post(`${BACKEND_URL}/card_comment`, {
      data: { card_id: card.node_id, key: `c-${s}`, text, to: [long, other] },
    });
    expect(posted.ok(), await posted.text()).toBe(true);

    await page.setViewportSize({ width: 320, height: 720 });
    await page.goto(KANBAN_URL);
    const opener = await boardTile(page, card.node_id);
    await expect(opener).toBeAttached({ timeout: 30_000 });
    await opener.scrollIntoViewIfNeeded();
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    const line = detail
      .locator("[data-entry-id]")
      .filter({ hasText: text })
      .locator("[data-delivery-state]");
    await expect(line).toHaveCount(1, { timeout: 30_000 });
    await line.scrollIntoViewIfNeeded();
    await expect(line).toContainText("Not delivered to");
    await expect(line).toContainText("and 1 more");
    const first = line.locator("[data-delivery-first]");
    await expect(first).toHaveText(long);
    await expect(first).toBeVisible();
    const seen = await first.evaluate((el) => {
      // Ten characters of the line's own type: the least of a name it shows.
      const probe = document.createElement("span");
      probe.textContent = "0".repeat(10);
      probe.style.font = getComputedStyle(el).font;
      probe.style.position = "absolute";
      probe.style.whiteSpace = "pre";
      document.body.append(probe);
      const ten = probe.getBoundingClientRect().width;
      probe.remove();
      const box = el.getBoundingClientRect();
      return {
        width: box.width,
        right: box.right,
        ten,
        viewport: document.documentElement.clientWidth,
        pageScrolls:
          document.documentElement.scrollWidth >
          document.documentElement.clientWidth,
      };
    });
    expect(
      seen.width,
      `the name keeps its first letters in view: ${JSON.stringify(seen)}`,
    ).toBeGreaterThanOrEqual(seen.ten - 1);
    expect(seen.right, JSON.stringify(seen)).toBeLessThanOrEqual(seen.viewport);
    expect(seen.pageScrolls, "no sideways scroll at 320 px").toBe(false);
    await page.screenshot({
      path: testInfo.outputPath(
        `delivery-long-name-320-${testInfo.project.name}.png`,
      ),
    });
    // The card pane narrower still, down to the Hylla sidebar's narrowest
    // (230 px): at every width the name keeps its first ten letters, or the
    // whole line where the line is narrower, and "and 1 more" stays inside
    // the line, under the name where both do not fit.
    const narrowed = await line.evaluate((li) => {
      const panel = li.closest(
        '[data-testid="kanban-card-detail"]',
      ) as HTMLElement;
      const name = li.querySelector("[data-delivery-first]") as HTMLElement;
      const more = name.nextElementSibling as HTMLElement | null;
      const probe = document.createElement("span");
      probe.textContent = "0".repeat(10);
      probe.style.font = getComputedStyle(name).font;
      probe.style.position = "absolute";
      probe.style.whiteSpace = "pre";
      document.body.append(probe);
      const ten = probe.getBoundingClientRect().width;
      probe.remove();
      const widths: {
        pane: number;
        name: number;
        room: number;
        nameInside: boolean;
        moreInside: boolean;
        moreText: string;
      }[] = [];
      for (let pane = 320; pane >= 220; pane -= 10) {
        panel.style.width = `${pane}px`;
        const line = li.getBoundingClientRect();
        const box = name.getBoundingClientRect();
        const rest = more?.getBoundingClientRect();
        widths.push({
          pane,
          name: box.width,
          // The line's room for names, past its icon.
          room: line.right - box.left,
          nameInside: box.right <= line.right + 0.5,
          moreInside: rest !== undefined && rest.right <= line.right + 0.5,
          moreText: more?.textContent ?? "",
        });
      }
      panel.style.width = "230px";
      return { ten, widths };
    });
    await page.screenshot({
      path: testInfo.outputPath(
        `delivery-long-name-230-${testInfo.project.name}.png`,
      ),
    });
    for (const at of narrowed.widths) {
      const said = JSON.stringify({ ten: narrowed.ten, ...at });
      expect(
        at.name,
        `the name keeps its first letters: ${said}`,
      ).toBeGreaterThanOrEqual(Math.min(narrowed.ten, at.room) - 1);
      expect(at.nameInside, said).toBe(true);
      expect(at.moreInside, said).toBe(true);
      expect(at.moreText.trim(), said).toBe("and 1 more");
    }
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
