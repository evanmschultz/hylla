import { mkdirSync, rmSync } from "node:fs";
import path from "node:path";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { AxeBuilder, WCAG_TAGS } from "./a11y-scan";
import { BACKEND_URL } from "./backend";
import { openPinnedBox } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import { workResults } from "./work-writes";

/**
 * A settings change an agent asks for, decided on the board against the LIVE
 * devserver (DL-631 item 2). The request is made the way an orchestrator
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

/** The column the card `id` is in, as the desktop reads it. */
async function columnOf(page: Page, id: string): Promise<string | null> {
  const res = await page.request.get(
    `${BACKEND_URL}/kanban_card?id=${encodeURIComponent(id)}`,
  );
  expect(res.ok()).toBe(true);
  const body = (await res.json()) as {
    free_card: { column: string } | null;
  };
  return body.free_card?.column ?? null;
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
  const opener = page.locator(`[data-board-card-id="${asked.cardNode}"]`);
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

test.describe("a settings request on the board (live devserver)", () => {
  let found: number | null = null;

  test.beforeEach(async ({ page }) => {
    test.setTimeout(240_000);
    await holdSetting();
    found = await shownDays(page);
  });

  test.afterEach(async ({ page }) => {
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
      await page.keyboard.press("Tab");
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
      "Denied. Nothing was changed.",
    );
    await expect(detail).toContainText("Keep the list short.");
    expect(await shownDays(page), "a denial applied nothing").toBe(before);
    // Decided, it says what was asked, no longer what would happen.
    await expect(request).toContainText("Asked to change 1 setting.");
    await expect(request).not.toContainText("would change");
    // Every delivery line names someone at this width, never "Not delivered
    // to" and nothing after it.
    const firsts = detail.locator("[data-delivery-first]");
    await expect(firsts.first()).toBeVisible();
    for (const first of await firsts.all()) {
      await expect(first).not.toHaveText("");
      const box = await first.boundingBox();
      expect(box?.width ?? 0, "a delivery line shows its name").toBeGreaterThan(
        8,
      );
    }
    // The denial went to the asker, by the same name.
    await expect(
      detail.locator(`[data-delivery-names*='"${ASKER}"']`).first(),
    ).toBeAttached();
    // Decided, it waits on the person no more (DL-561).
    await expect.poll(() => columnOf(page, denied.cardNode)).not.toBe(waiting);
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
      "Approved. The change is applied.",
    );
    await expect.poll(() => shownDays(page)).toBe(days);
    await expect
      .poll(() => columnOf(page, approved.cardNode))
      .toBe(await columnOf(page, denied.cardNode));
    await page.screenshot({
      path: testInfo.outputPath(`settings-request-approved-${project}.png`),
    });

    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
