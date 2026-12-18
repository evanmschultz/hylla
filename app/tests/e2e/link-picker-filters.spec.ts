import type { Locator, Page, TestInfo } from "@playwright/test";
import { ORCH, type OwnCard, ownCard } from "./board-own-card";
import { ownStamp } from "./board-own-column";
import { boardTile } from "./board-tile";
import { openPinnedBox } from "./card-box";
import {
  fakeKeyboard,
  mountPhoneHandling,
  showKeyboard,
} from "./fake-keyboard";
import { pressTab } from "./focus-tab";
import { picture } from "./picture";
import { pickOption } from "./select-option";
import { expect, test } from "./strict-page";
import { workWrite } from "./work-writes";

/**
 * THE `[[` PICKER'S FILTERS, against the live devserver: a Filters button
 * beside the search field opens one row under it, with a Column list and an
 * "Archived too" switch.
 *
 * The first part chooses no filter, so it sends no new request field. The
 * second part chooses filters, which the backend reads as `in_column` and
 * `archived`.
 *
 * Each test makes its own cards, whose shared word no other card holds.
 */

const KANBAN_URL = "/kanban.html";

/** The shipped columns, by their shown names, in the board's order. */
const SHIPPED = ["Backlog", "Running", "Waiting on you", "Done"];

/** The cards one test makes: three to find, and one to write on. */
interface Cards {
  /** Backlog; sorts first by title, so the one archived in part two. */
  alpha: OwnCard;
  /** Backlog. */
  bravo: OwnCard;
  /** Waiting on you. */
  charlie: OwnCard;
  /** The card whose comment box is typed in. */
  host: OwnCard;
  /** The shared word, as a person types it. */
  word: string;
}

/** Four cards of this test's own; the shared word carries this run's stamp. */
function makeCards(info: TestInfo): Cards {
  // Letters and digits only, so it stays one title word.
  const tag = ownStamp(info)
    .replace(/[^a-z0-9]/gi, "")
    .toLowerCase();
  const word = `filt${tag}`;
  const card = (what: string, column: string, title: string) =>
    ownCard(info, what, {
      column,
      title,
      body: "Made by link-picker-filters.spec.ts.",
    });
  return {
    alpha: card("filters-alpha", "backlog", `Alpha ${word}`),
    bravo: card("filters-bravo", "backlog", `Bravo ${word}`),
    charlie: card("filters-charlie", "waiting_on_human", `Charlie ${word}`),
    host: card("filters-host", "backlog", "Link filters host"),
    word,
  };
}

/**
 * A row that shows `card`'s title first, its column after. Copied from
 * `link-picker-words.spec.ts` (not exported there).
 */
function row(card: OwnCard): RegExp {
  return new RegExp(`^${card.title.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`);
}

interface Picker {
  form: Locator;
  box: Locator;
  field: Locator;
  list: Locator;
  options: Locator;
}

/**
 * Opens `host` from the board, types `See [[` and then `query` in the
 * picker's search field, as a person does. Copied from `search` in
 * `link-picker-words.spec.ts` (not exported there); an empty `query` types
 * nothing after `[[`.
 */
async function search(
  page: Page,
  host: OwnCard,
  query: string,
): Promise<Picker> {
  await page.goto(KANBAN_URL);
  const opener = await boardTile(page, host.id);
  await expect(opener).toBeVisible({ timeout: 30_000 });
  await opener.click();
  const detail = page.getByTestId("kanban-card-detail");
  await expect(detail).toHaveAttribute("data-card-id", host.id);
  await openPinnedBox(detail);
  const form = detail.getByTestId("kanban-comment-form");
  const box = form.getByRole("textbox");
  await box.focus();
  await page.keyboard.type("See [[");
  const field = form.getByRole("combobox", { name: "Link to" });
  await expect(field).toBeFocused();
  if (query !== "") await page.keyboard.type(query);
  const list = form.getByRole("listbox", { name: "What you can link" });
  // The rows stay marked busy until the page for these words is drawn.
  await expect(list).not.toHaveAttribute("aria-busy", "true");
  return { form, box, field, list, options: list.getByRole("option") };
}

/** The Filters button, named as it is with no filter on. */
function filtersOff(form: Locator): Locator {
  return form.getByRole("button", { name: "Filters", exact: true });
}

/** The Filters button, named as it is with a filter on. */
function filtersOn(form: Locator): Locator {
  return form.getByRole("button", { name: "Filters, on", exact: true });
}

/** The row's Column control. */
function columnControl(form: Locator): Locator {
  return form.getByRole("combobox", { name: "Column" });
}

/** The row's Archived too switch. */
function archivedSwitch(form: Locator): Locator {
  return form.getByRole("switch", { name: "Archived too" });
}

/** The open Column list, drawn apart from the picker. */
function columnList(page: Page): Locator {
  return page.locator('[data-slot="select-content"]');
}

/** Opens the Column list and waits for the board's columns in it. */
async function openColumnList(page: Page, form: Locator): Promise<Locator> {
  await columnControl(form).click();
  const list = columnList(page);
  await expect(list).toBeVisible();
  await expect(
    list.getByRole("option", { name: "Backlog", exact: true }),
  ).toBeVisible();
  return list;
}

/**
 * What of the picker is out of sight on the phone. Copied from
 * `pickerHeadFaults` in `phone-link-picker.spec.ts` (not exported there):
 * its search field or Close above what is held at the top of the pinned
 * area, under the keyboard, or drawn over; or its list running on under the
 * keyboard.
 */
function pickerHeadFaults(): string[] {
  const picker = document.querySelector<HTMLElement>("[data-link-picker]");
  if (picker === null) return ["no picker"];
  const field = picker.querySelector<HTMLElement>("[cmdk-input]");
  const close = [
    ...picker.querySelectorAll<HTMLElement>(
      'button[aria-label="Close, keep [[ as text"]',
    ),
  ].find((b) => b.offsetHeight > 0);
  const dock = picker.closest<HTMLElement>("[data-card-dock]");
  const form = picker.closest<HTMLElement>("form");
  const vv = window.visualViewport;
  if (field === null || close === undefined || dock === null || vv === null)
    return ["no field, Close, pinned area or visual viewport"];
  const area = dock.getBoundingClientRect();
  let top = area.top + dock.clientTop;
  for (const held of form?.querySelectorAll<HTMLElement>(
    "[data-composer-held]",
  ) ?? [])
    if (held.offsetHeight > 0)
      top = Math.max(top, held.getBoundingClientRect().bottom);
  const bottom = Math.min(area.bottom, vv.offsetTop + vv.height);
  const faults: string[] = [];
  for (const [name, el] of [
    ["search field", field],
    ["Close", close],
  ] as const) {
    const r = el.getBoundingClientRect();
    const at = `${Math.round(r.top)}..${Math.round(r.bottom)} in ${Math.round(top)}..${Math.round(bottom)}`;
    if (r.top < top - 0.5) faults.push(`${name} under what is held: ${at}`);
    else if (r.bottom > bottom + 0.5)
      faults.push(`${name} under the keyboard: ${at}`);
    else {
      const hit = document.elementFromPoint(
        r.left + r.width / 2,
        r.top + r.height / 2,
      );
      if (hit === null || !(el.contains(hit) || hit.contains(el)))
        faults.push(`${name} drawn over by ${hit?.outerHTML.slice(0, 80)}`);
    }
  }
  const foot = picker.getBoundingClientRect().bottom;
  if (foot > bottom + 0.5)
    faults.push(
      `the list under the keyboard: picker ends at ${Math.round(foot)}, past ${Math.round(bottom)}`,
    );
  return faults;
}

/** Copied from `phone-link-picker.spec.ts` (not exported there). */
async function expectHeadShown(
  page: Page,
  info: TestInfo,
  what: string,
): Promise<void> {
  await expect
    .poll(() => page.evaluate(pickerHeadFaults), {
      message: what,
      timeout: 3_000,
    })
    .toEqual([])
    .catch(async (e) => {
      await page.screenshot({
        path: info.outputPath(`picker-cut-${what.replace(/\W+/g, "-")}.png`),
      });
      throw e;
    });
}

/** The list's drawn height, in px. */
function listHeight(list: Locator): Promise<number> {
  return list.evaluate((el) => el.getBoundingClientRect().height);
}

test.describe("the [[ picker's filters work on any backend (live devserver)", () => {
  test.skip(
    ({ viewport }) => viewport?.width === 375,
    "desktop sizes: the 768 and 1280 projects run it",
  );
  test.beforeEach(() => {
    test.setTimeout(120_000);
  });

  test("Filters opens one row with Column and Archived too, and keeps focus in the search field", async ({
    page,
  }, info) => {
    const c = makeCards(info);
    const { form, field, list, options } = await search(page, c.host, "");
    const button = filtersOff(form);
    await expect(button).toBeVisible();
    await expect(button).toHaveAttribute("aria-expanded", "false");
    await expect(columnControl(form)).toHaveCount(0);
    await expect(archivedSwitch(form)).toHaveCount(0);
    await picture(page, info, "filters-closed");

    await button.click();
    await expect(button).toHaveAttribute("aria-expanded", "true");
    await expect(columnControl(form)).toBeVisible();
    await expect(columnControl(form)).toContainText("All columns");
    await expect(archivedSwitch(form)).toBeVisible();
    await expect(archivedSwitch(form)).not.toBeChecked();
    // A press leaves focus in the search field: typing goes on.
    await expect(field).toBeFocused();
    await page.keyboard.type(c.word);
    await expect(list).not.toHaveAttribute("aria-busy", "true");
    await expect(options).toHaveCount(3);
    await expect(options.filter({ hasText: row(c.charlie) })).toHaveCount(1);
    await picture(page, info, "filters-open");

    const columns = await openColumnList(page, form);
    const names = await columns.getByRole("option").allTextContents();
    expect(names[0]).toBe("All columns");
    // Other specs add columns of their own while this runs, so the shipped
    // ones are checked in their order among whatever else is there.
    expect(names.slice(1).filter((n) => SHIPPED.includes(n))).toEqual(SHIPPED);
    expect(
      names.filter((n) => n.includes("_")),
      "no column named by its id",
    ).toEqual([]);
    await picture(page, info, "filters-columns");
    // Escape closes the list alone; the picker stays open.
    await page.keyboard.press("Escape");
    await expect(columns).toHaveCount(0);
    await expect(form.locator("[data-link-picker]")).toBeVisible();
    await expect(columnControl(form)).toContainText("All columns");
    await expect(filtersOff(form)).toBeVisible();

    await filtersOff(form).click();
    await expect(columnControl(form)).toHaveCount(0);
    await expect(archivedSwitch(form)).toHaveCount(0);
    await expect(filtersOff(form)).toHaveAttribute("aria-expanded", "false");
  });

  test("by keyboard: Tab reaches Filters, Return opens the row into Column, Escape closes the picker", async ({
    page,
  }, info) => {
    const c = makeCards(info);
    const { form, field } = await search(page, c.host, c.word);
    await expect(field).toBeFocused();
    await pressTab(page);
    await expect(filtersOff(form)).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(columnControl(form)).toBeFocused();
    await expect(archivedSwitch(form)).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(form.locator("[data-link-picker]")).toHaveCount(0);
  });

  test("the File tab has no Filters button", async ({ page }, info) => {
    const c = makeCards(info);
    const { form } = await search(page, c.host, "");
    await expect(filtersOff(form)).toBeVisible();
    await form.getByRole("tab", { name: "File", exact: true }).click();
    await expect(
      form.getByRole("tab", { name: "File", exact: true }),
    ).toHaveAttribute("aria-selected", "true");
    await expect(form.getByRole("button", { name: /^Filters/ })).toHaveCount(0);
  });

  test("the open row in the dark look", async ({ page }, info) => {
    const c = makeCards(info);
    // The board paints its scheme once, as it loads: `search` loads it.
    await page.emulateMedia({ colorScheme: "dark" });
    const { form } = await search(page, c.host, c.word);
    await expect(page.locator("html")).toHaveClass(/\bdark\b/);
    await filtersOff(form).click();
    await expect(archivedSwitch(form)).toBeVisible();
    await picture(page, info, "filters-open-dark");
  });
});

test.describe("phone: the [[ picker's filters keep to one row (live devserver)", () => {
  test.skip(
    ({ viewport }) => viewport?.width !== 375,
    "a phone's size: the 375x667 projects run it",
  );

  test("the open row keeps the head whole, sits on one line, and takes one row from the list", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const host = ownCard(info, "filters-phone-host", {
      column: "backlog",
      title: "Filters phone host",
      body: "Made by link-picker-filters.spec.ts.",
    });
    // Set up exactly as `phone-link-picker.spec.ts` does.
    await page.addInitScript(fakeKeyboard);
    await page.goto(KANBAN_URL);
    const opener = await boardTile(page, host.id, { firstRead: 60_000 });
    await expect(opener).toBeVisible({ timeout: 60_000 });
    await opener.click();
    await mountPhoneHandling(page);
    const detail = page.getByTestId("kanban-card-detail");
    await openPinnedBox(detail);
    const form = detail.getByTestId("kanban-comment-form");
    const box = form.getByRole("textbox");
    await box.focus();
    const height = page.viewportSize()?.height ?? 0;
    await showKeyboard(page, Math.round(height * 0.45));

    await page.keyboard.type("Look at [[");
    const field = form.getByRole("combobox", { name: "Link to" });
    await expect(field).toBeFocused();
    await expectHeadShown(page, info, "opened");
    // A letter many cards hold, so the list fills its room.
    await page.keyboard.type("e");
    const list = form.getByRole("listbox", { name: "What you can link" });
    await expect(form.getByRole("option").first()).toBeVisible();
    await expect(list).not.toHaveAttribute("aria-busy", "true");
    expect(
      await list.evaluate((el) => el.scrollHeight > el.clientHeight),
      "the list must overflow its room for its height to show the row's cost",
    ).toBe(true);
    const closed = await listHeight(list);
    await picture(page, info, "filters-phone-closed");

    await filtersOff(form).click();
    const column = columnControl(form);
    await expect(column).toBeVisible();
    await expect(archivedSwitch(form)).toBeVisible();
    await expectHeadShown(page, info, "filters open");

    const shape = await form
      .locator("[data-link-picker]")
      .evaluate((picker) => {
        const fieldset = picker.querySelector<HTMLElement>("fieldset");
        const trigger = picker.querySelector<HTMLElement>(
          '[role="combobox"][aria-label="Column"]',
        );
        const label = picker
          .querySelector<HTMLElement>('[role="switch"]')
          ?.closest<HTMLElement>("label");
        const button = [...picker.querySelectorAll<HTMLElement>("button")].find(
          (b) => b.getAttribute("aria-label")?.startsWith("Filters") ?? false,
        );
        const listEl = picker.querySelector<HTMLElement>('[role="listbox"]');
        const vv = window.visualViewport;
        if (!fieldset || !trigger || !label || !button || !listEl || !vv)
          throw new Error("no filters row, its controls, the list or viewport");
        const p = picker.getBoundingClientRect();
        const t = trigger.getBoundingClientRect();
        const l = label.getBoundingClientRect();
        return {
          pickerRight: p.right,
          trigger: { top: t.top, right: t.right, height: t.height },
          label: { top: l.top, right: l.right, height: l.height },
          button: {
            height: button.getBoundingClientRect().height,
            size: button.getAttribute("data-size"),
          },
          row: fieldset.getBoundingClientRect().height,
          listBottom: listEl.getBoundingClientRect().bottom,
          keyboardTop: vv.offsetTop + vv.height,
        };
      });
    // One line: the Column control and the switch's label share a top, and
    // neither runs past the picker's right edge.
    expect(Math.abs(shape.trigger.top - shape.label.top)).toBeLessThanOrEqual(
      2,
    );
    expect(shape.trigger.right).toBeLessThanOrEqual(shape.pickerRight + 0.5);
    expect(shape.label.right).toBeLessThanOrEqual(shape.pickerRight + 0.5);
    // Finger size is the phone build's (`data-size="touch"`). The board page
    // stands in for it here and draws the desktop's 32 px controls, so 44 px
    // is asserted only where the build draws touch size.
    const touch = shape.button.size === "touch";
    if (!touch)
      info.annotations.push({
        type: "not proven here",
        description:
          "44 px controls: the board page is not the phone build, so its controls draw at the desktop's 32 px",
      });
    const least = touch ? 44 : 32;
    for (const [name, h] of [
      ["Filters", shape.button.height],
      ["Column", shape.trigger.height],
      ["Archived too", shape.label.height],
    ] as const)
      expect(h, `${name} is at least ${least} px tall`).toBeGreaterThanOrEqual(
        least - 0.5,
      );
    expect(
      shape.listBottom,
      "the list ends above the keyboard",
    ).toBeLessThanOrEqual(shape.keyboardTop + 0.5);
    // A scroll refits the picker even if opening Filters kept its outer
    // height unchanged. The row still takes its own room only once.
    const rowCost = () =>
      expect
        .poll(
          async () => Math.abs(closed - (await listHeight(list)) - shape.row),
          { message: `the list lost the row's ${shape.row} px` },
        )
        .toBeLessThanOrEqual(4);
    await rowCost();
    await form.evaluate((el) => {
      const area = el.parentElement;
      if (!area) throw new Error("no pinned area");
      area.dispatchEvent(new Event("scroll"));
    });
    await expectHeadShown(page, info, "filters refitted");
    await rowCost();
    await picture(page, info, "filters-phone-open");
  });
});

test.describe("the [[ picker's filters with the Rust half (live devserver)", () => {
  test.skip(
    ({ viewport }) => viewport?.width === 375,
    "desktop sizes: the 768 and 1280 projects run it",
  );
  test.beforeEach(() => {
    test.setTimeout(120_000);
  });

  test("choosing a column lists only its cards, and All columns lists all again", async ({
    page,
  }, info) => {
    const c = makeCards(info);
    const { form, list, options } = await search(page, c.host, c.word);
    await expect(options).toHaveCount(3);
    await filtersOff(form).click();
    await openColumnList(page, form);
    await pickOption(page, "Waiting on you");
    await expect(list).not.toHaveAttribute("aria-busy", "true");
    await expect(options).toHaveText([row(c.charlie)]);
    // The row names its column as the board does, never by its id.
    await expect(options.first()).toHaveAccessibleName(/Waiting on you$/);
    await expect(options.first()).not.toContainText("waiting_on_human");
    await expect(filtersOn(form)).toBeVisible();
    await expect(filtersOn(form).locator("[data-filters-on]")).toBeVisible();

    await openColumnList(page, form);
    await pickOption(page, "All columns");
    await expect(list).not.toHaveAttribute("aria-busy", "true");
    await expect(options).toHaveCount(3);
    for (const card of [c.alpha, c.bravo, c.charlie])
      await expect(options.filter({ hasText: row(card) })).toHaveCount(1);
    await expect(filtersOff(form)).toBeVisible();
    await expect(form.locator("[data-filters-on]")).toHaveCount(0);
  });

  test("Archived too lists an archived card last, marked, and links it by its title", async ({
    page,
  }, info) => {
    const c = makeCards(info);
    workWrite("hylla_card_archive", { card_key: c.alpha.key, author: ORCH });
    const { form, box, list, options } = await search(page, c.host, c.word);
    await expect(options).toHaveCount(2);
    await expect(options.filter({ hasText: row(c.alpha) })).toHaveCount(0);

    await filtersOff(form).click();
    await archivedSwitch(form).click();
    await expect(archivedSwitch(form)).toBeChecked();
    await expect(list).not.toHaveAttribute("aria-busy", "true");
    await expect(options).toHaveCount(3);
    // Its title sorts first, so last proves archived after equal matches.
    const archived = options.last();
    await expect(archived).toHaveText(row(c.alpha));
    await expect(archived.getByText("Archived", { exact: true })).toBeVisible();
    await expect(filtersOn(form)).toBeVisible();
    await picture(page, info, "filters-archived-row");

    await archived.click();
    await expect(list).toHaveCount(0);
    await expect(box).toHaveValue(`See ${c.alpha.title}`);
    await expect(form.locator("[data-link-shown]")).toHaveText(c.alpha.title);
    await form
      .getByRole("button", { name: "Send comment", exact: true })
      .click();
    await expect(box).toHaveValue("");

    const detail = page.getByTestId("kanban-card-detail");
    const links = detail.getByRole("list", { name: "Links in this comment" });
    await expect(links).toHaveCount(1);
    await expect(
      links.getByRole("link", { name: c.alpha.title, exact: true }),
    ).toBeVisible();
    await expect(links).not.toContainText("left the board");
    await expect(links).not.toContainText("not on the board");
  });

  test("the picker opened again starts with no filter and the row closed", async ({
    page,
  }, info) => {
    const c = makeCards(info);
    const { form, box } = await search(page, c.host, c.word);
    await filtersOff(form).click();
    await archivedSwitch(form).click();
    await expect(filtersOn(form)).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(form.locator("[data-link-picker]")).toHaveCount(0);

    await box.fill("");
    await box.focus();
    await page.keyboard.type("See [[");
    await expect(form.getByRole("combobox", { name: "Link to" })).toBeFocused();
    await expect(filtersOff(form)).toBeVisible();
    await expect(filtersOff(form)).toHaveAttribute("aria-expanded", "false");
    await expect(columnControl(form)).toHaveCount(0);
    await expect(archivedSwitch(form)).toHaveCount(0);
  });
});
