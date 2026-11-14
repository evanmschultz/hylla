import type { Locator, Page, TestInfo } from "@playwright/test";
import { type OwnCard, ownCard } from "./board-own-card";
import { ownStamp } from "./board-own-column";
import { boardTile } from "./board-tile";
import { openPinnedBox } from "./card-box";
import { expect, test } from "./strict-page";

/**
 * THE `[[` PICKER FINDS A CARD BY THE WORDS OF ITS TITLE, against the live
 * devserver: every typed word is a word of the title, in any order, and the
 * last may be only the start of one. A title that starts with the typed
 * text comes first, then one that holds it unbroken, then one with the words
 * in the typed order, then any order.
 *
 * Each test makes its own cards, whose two words no other card holds.
 */

const KANBAN_URL = "/kanban.html";

/** The cards one test makes: four to find, and one to write on. */
interface Cards {
  /** Starts with the two words, in order. */
  starts: OwnCard;
  /** Both words, the other order. */
  other: OwnCard;
  /** Both words, in order, but not next to each other. */
  apart: OwnCard;
  /** Only the first word: never a match for both. */
  one: OwnCard;
  /** The card whose comment box is typed in. */
  host: OwnCard;
  /** The two words, as a person types them. */
  zeta: string;
  quill: string;
}

/** Five cards of this test's own; the two words carry this run's stamp. */
function makeCards(info: TestInfo): Cards {
  // Letters and digits only, so each stays one title word.
  const tag = ownStamp(info)
    .replace(/[^a-z0-9]/gi, "")
    .toLowerCase();
  const zeta = `zeta${tag}`;
  const quill = `quill${tag}`;
  const card = (what: string, title: string) =>
    ownCard(info, what, {
      column: "backlog",
      title,
      body: "Made by link-picker-words.spec.ts.",
    });
  return {
    starts: card("words-starts", `Zeta${tag} ${quill} notes`),
    other: card("words-other", `The ${quill} of ${zeta}`),
    apart: card("words-apart", `About ${zeta} and its ${quill}`),
    one: card("words-one", `Only ${zeta} here`),
    host: card("words-host", "Link words host"),
    zeta,
    quill,
  };
}

/** A row that shows `card`'s title first, its column after. */
function row(card: OwnCard): RegExp {
  return new RegExp(`^${card.title.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`);
}

/**
 * Opens `host` from the board, types `See [[` and then `query` in the
 * picker's search field, as a person does.
 */
async function search(
  page: Page,
  host: OwnCard,
  query: string,
): Promise<{ form: Locator; box: Locator; list: Locator; options: Locator }> {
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
  await expect(form.getByRole("combobox", { name: "Link to" })).toBeFocused();
  await page.keyboard.type(query);
  const list = form.getByRole("listbox", { name: "What you can link" });
  // The rows stay marked busy until the page for these words is drawn.
  await expect(list).not.toHaveAttribute("aria-busy", "true");
  return { form, box, list, options: list.getByRole("option") };
}

test.describe("the [[ picker finds a card by the words of its title (live devserver)", () => {
  test.beforeEach(() => {
    test.setTimeout(120_000);
  });

  test("typing two words lists every card whose title holds both", async ({
    page,
  }, testInfo) => {
    const c = makeCards(testInfo);
    const { form, box, list, options } = await search(
      page,
      c.host,
      `${c.zeta} ${c.quill}`,
    );
    // Starts with the text, then the words in order, then in any order.
    await expect(options).toHaveText([
      row(c.starts),
      row(c.apart),
      row(c.other),
    ]);
    await expect(list.getByText(c.one.title)).toHaveCount(0);
    const project = testInfo.project.name;
    const shot = testInfo.outputPath(`picker-words-${project}.png`);
    await page.screenshot({ path: shot });
    await testInfo.attach(`picker-words-${project}`, {
      path: shot,
      contentType: "image/png",
    });

    // The keyboard picks the second row: a card found by its words.
    await expect(options.first()).toHaveAttribute("aria-selected", "true");
    await page.keyboard.press("ArrowDown");
    await expect(options.nth(1)).toHaveAttribute("aria-selected", "true");
    await page.keyboard.press("Enter");
    await expect(list).toHaveCount(0);
    // The box shows the link as its words, marked; never its Markdown.
    await expect(box).toHaveValue(`See ${c.apart.title}`);
    await expect(form.locator("[data-link-shown]")).toHaveText(c.apart.title);
  });

  test("the words in the other order find the same cards", async ({
    page,
  }, testInfo) => {
    const c = makeCards(testInfo);
    const { options } = await search(page, c.host, `${c.quill} ${c.zeta}`);
    // In the typed order first; the two in any order then go by title.
    await expect(options).toHaveText([
      row(c.other),
      row(c.apart),
      row(c.starts),
    ]);
  });

  test("the last word may be only its start", async ({ page }, testInfo) => {
    const c = makeCards(testInfo);
    const { options } = await search(page, c.host, `${c.zeta} qui`);
    await expect(options).toHaveText([
      row(c.starts),
      row(c.apart),
      row(c.other),
    ]);
  });

  test("a text that stands unbroken in a title still finds it first, as before", async ({
    page,
  }, testInfo) => {
    const c = makeCards(testInfo);
    const { options } = await search(page, c.host, `${c.zeta} ${c.quill} no`);
    // "no" starts no word of the other titles, so this card is the only one.
    await expect(options).toHaveText([row(c.starts)]);
  });
});
