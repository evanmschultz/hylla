import AxeBuilder from "@axe-core/playwright";
import { expect, type Page, test } from "@playwright/test";
import { BACKEND_URL } from "./backend";
import { collectBrowserErrors } from "./console-collectors";

/**
 * Files a board card links to, opened from its panel against the LIVE
 * devserver: the bytes come from `/attachment` reading the linked file on
 * disk, never a copy. The phone app renders this same screen, so every
 * viewport runs it.
 *
 * SEED CONTRACT — `fixtures/e2e-seed-board.json` writes one card per viewport
 * project keyed `e2e-attach-<project>`, linking a PNG and a Markdown file. The
 * spec only reads it.
 */

const KANBAN_URL = "/kanban.html";
const IMAGE = "128x128.png";
const TEXT = "README.md";

interface FreeCard {
  id: string;
  title: string;
  column: string;
  attachments: { attachment_id: string; file_name: string }[];
}

async function attachCard(page: Page, project: string): Promise<FreeCard> {
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
  const card = (
    (await res.json()) as { free_cards: FreeCard[] }
  ).free_cards.find((c) => c.id.endsWith(`/e2e-attach-${project}`));
  if (card === undefined)
    throw new Error(
      `no attachment card seeded for ${project}; the devserver runs without --seed-board`,
    );
  return card;
}

async function openPanel(page: Page, card: FreeCard) {
  await page.goto(KANBAN_URL);
  const button = page.locator(
    `[data-column="${card.column}"] [data-board-card-id="${card.id}"]`,
  );
  await expect(button).toBeVisible({ timeout: 30_000 });
  await button.click();
  const detail = page.getByTestId("kanban-card-detail");
  await expect(detail).toBeVisible();
  return { button, detail };
}

test.describe("board card linked files (live devserver)", () => {
  test("shows the card's files, opens each in the viewer, and closes back to the card", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const card = await attachCard(page, project);
    expect(card.attachments.map((a) => a.file_name).sort()).toEqual(
      [IMAGE, TEXT].sort(),
    );

    const { button, detail } = await openPanel(page, card);
    // The board says the card carries files before it is opened.
    await expect(button.getByTestId("kanban-card-files")).toHaveText(
      "2 linked files",
    );

    const files = detail.getByRole("region", { name: "Linked files (2)" });
    await expect(files).toContainText("Nothing is copied.");
    const thumb = files.getByRole("button", {
      name: `Open linked file ${IMAGE}`,
    });
    // The thumbnail is the file's real bytes, decoded by the browser.
    await expect
      .poll(() =>
        thumb
          .locator("img")
          .evaluate(
            (img: HTMLImageElement) => img.complete && img.naturalWidth,
          ),
      )
      .toBe(128);
    await page.screenshot({
      path: testInfo.outputPath(`board-attachments-card-${project}.png`),
    });

    // Image: the viewer shows it; Back returns to the card, focus on the file.
    await thumb.click();
    const viewer = page.getByTestId("attachment-viewer");
    await expect(viewer).toBeVisible();
    const shown = viewer.getByRole("img", { name: IMAGE });
    await expect
      .poll(() =>
        shown.evaluate(
          (img: HTMLImageElement) => img.complete && img.naturalWidth,
        ),
      )
      .toBe(128);
    const axe = await new AxeBuilder({ page })
      .include('[data-testid="attachment-viewer"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await page.screenshot({
      path: testInfo.outputPath(`board-attachments-image-${project}.png`),
    });
    await viewer.getByRole("button", { name: "Back to card" }).click();
    await expect(viewer).toBeHidden();
    await expect(detail).toBeVisible();
    await expect(thumb).toBeFocused();

    // Text: shown as text, and Escape is the same way back.
    const chip = files.getByRole("button", {
      name: new RegExp(`^Open linked file ${TEXT.replace(".", "\\.")}, `),
    });
    await chip.click();
    await expect(viewer).toBeVisible();
    await expect(viewer.getByTestId("attachment-text")).toContainText(
      "--seed-board",
    );
    await page.screenshot({
      path: testInfo.outputPath(`board-attachments-text-${project}.png`),
    });
    await page.keyboard.press("Escape");
    await expect(viewer).toBeHidden();
    await expect(detail).toBeVisible();
    await expect(chip).toBeFocused();

    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
