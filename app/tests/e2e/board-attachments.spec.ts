import AxeBuilder from "@axe-core/playwright";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { BACKEND_URL } from "./backend";
import { collectBrowserErrors } from "./console-collectors";

/**
 * Files a board card links to, opened from its panel against the LIVE
 * devserver: the bytes come from `/attachment` reading the linked file on
 * disk, never a copy. The phone app renders this same screen, so every
 * viewport runs it.
 *
 * SEED CONTRACT — `fixtures/e2e-seed-board.json` writes one card per viewport
 * project keyed `e2e-attach-<project>`, linking a PNG, a Markdown file and a
 * twelve-page PDF. The spec only reads it.
 */

const KANBAN_URL = "/kanban.html";
const IMAGE = "128x128.png";
const TEXT = "README.md";
/** Written by `fixtures/make-twelve-pages.py`; its font is not embedded. */
const PDF = "twelve-pages.pdf";
const PDF_PAGES = 12;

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
      [IMAGE, TEXT, PDF].sort(),
    );

    const { button, detail } = await openPanel(page, card);
    // The board says the card carries files before it is opened.
    await expect(button.getByTestId("kanban-card-files")).toHaveText(
      "3 linked files",
    );

    const files = detail.getByRole("region", { name: "Linked files (3)" });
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

  test("shows a PDF in Hylla's viewer: pages drawn as they come near, zoom, keys, and back to the card", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const card = await attachCard(page, project);
    const { detail } = await openPanel(page, card);
    const files = detail.getByRole("region", { name: "Linked files (3)" });
    const chip = files.getByRole("button", {
      name: new RegExp(`^Open linked file ${PDF.replace(".", "\\.")}, `),
    });

    // Everything pdf.js loads must come from the app or its backend: the
    // viewer has to work offline and under the shipped CSP.
    const requested: string[] = [];
    page.on("request", (r) => requested.push(r.url()));
    await chip.click();

    const viewer = page.getByTestId("attachment-viewer");
    const pdf = viewer.getByTestId("attachment-pdf");
    const count = viewer.getByTestId("pdf-page-count");
    const zoom = viewer.getByTestId("pdf-zoom");
    await expect(count).toHaveText(`Page 1 of ${PDF_PAGES}`);
    const pageN = (n: number) => pdf.locator(`[data-pdf-page="${n}"]`);
    await expect(pageN(1)).toHaveAttribute("data-drawn", "drawn");
    // The page's own words, from the file: selectable, and read aloud.
    await expect(pageN(1).locator(".hylla-pdf-text")).toContainText(
      `Hylla PDF fixture page 1 of ${PDF_PAGES}`,
    );
    // The picture is real ink, not a blank canvas.
    expect(await inkOn(pageN(1))).toBeGreaterThan(500);
    // A page well below the part on screen holds its place, undrawn.
    await expect(pageN(PDF_PAGES)).toHaveAttribute("data-drawn", "waiting");
    expect(await pdf.locator("canvas").count()).toBeLessThan(PDF_PAGES);

    const origins = new Set(requested.map((u) => new URL(u).origin));
    const allowed = new Set([
      new URL(page.url()).origin,
      new URL(BACKEND_URL).origin,
    ]);
    expect([...origins].filter((o) => !allowed.has(o))).toEqual([]);
    expect(requested.some((u) => /pdf\.worker/.test(u))).toBe(true);
    // The fixture embeds no font. Its ZapfDingbats line has no device font
    // to fall back on, so the app's own copy is fetched; its Helvetica is
    // the device's, and the GPL stand-in pdf.js carries is never asked for.
    const pdfjsData = () =>
      requested
        .map((u) => new URL(u).pathname)
        .filter((p) => p.startsWith("/pdfjs/"));
    await expect
      .poll(pdfjsData)
      .toContain("/pdfjs/standard_fonts/FoxitDingbats.pfb");
    expect(pdfjsData().filter((p) => /Liberation|\.ttf$/.test(p))).toEqual([]);

    const axe = await new AxeBuilder({ page })
      .include('[data-testid="attachment-viewer"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await page.screenshot({
      path: testInfo.outputPath(`board-attachments-pdf-first-${project}.png`),
    });

    // Scrolling brings a later page in and lets the first one go.
    await pageN(9).scrollIntoViewIfNeeded();
    await expect(pageN(9)).toHaveAttribute("data-drawn", "drawn");
    await expect(pageN(9).locator(".hylla-pdf-text")).toContainText(
      `Hylla PDF fixture page 9 of ${PDF_PAGES}`,
    );
    expect(await inkOn(pageN(9))).toBeGreaterThan(500);
    await expect(count).toHaveText(new RegExp(`^Page [89] of ${PDF_PAGES}$`));
    await expect(pageN(1)).toHaveAttribute("data-drawn", "waiting");
    expect(await pageAboveControls(viewer)).toBe(0);
    expect(await inkAboveControls(page, viewer)).toBe(0);
    await page.screenshot({
      path: testInfo.outputPath(`board-attachments-pdf-later-${project}.png`),
    });

    // Zoom: the page grows at once and is drawn again, sharper, when it rests.
    const widthOf = (n: number) =>
      pageN(n).evaluate((el) => el.getBoundingClientRect().width);
    const pixelsOf = (n: number) =>
      pageN(n)
        .locator("canvas")
        .evaluate((c: HTMLCanvasElement) => c.width);
    const fitWidth = await widthOf(9);
    const fitPixels = await pixelsOf(9);
    await viewer.getByRole("button", { name: "Zoom in" }).click();
    await expect(zoom).toHaveText("125%");
    expect(await widthOf(9)).toBeCloseTo(fitWidth * 1.25, 0);
    await expect.poll(() => pixelsOf(9)).toBeGreaterThan(fitPixels);
    // The controls stay in view while the wider page scrolls.
    await expect(viewer.getByRole("toolbar")).toBeInViewport({ ratio: 1 });

    // A two-finger spread on the page zooms it further.
    await pageN(9).evaluate((el) => {
      const box = el.getBoundingClientRect();
      const y = box.top + 40;
      const finger = (type: string, pointerId: number, x: number) =>
        el.dispatchEvent(
          new PointerEvent(type, {
            pointerId,
            pointerType: "touch",
            clientX: x,
            clientY: y,
            bubbles: true,
          }),
        );
      finger("pointerdown", 1, box.left + 100);
      finger("pointerdown", 2, box.left + 150);
      finger("pointermove", 2, box.left + 200);
      finger("pointerup", 2, box.left + 200);
      finger("pointerup", 1, box.left + 100);
    });
    await expect(zoom).toHaveText("250%");
    // Drawn again at the new size, not the old picture stretched.
    await expect.poll(() => pixelsOf(9)).toBeGreaterThan(fitPixels * 2.4);
    // Taken first, so a strip the checks below refuse can be looked at.
    await page.screenshot({
      path: testInfo.outputPath(`board-attachments-pdf-zoomed-${project}.png`),
    });
    expect(await pageAboveControls(viewer)).toBe(0);
    expect(await inkAboveControls(page, viewer)).toBe(0);
    await viewer.getByRole("button", { name: "Fit width" }).click();
    await expect(zoom).toHaveText("100%");
    expect(await widthOf(9)).toBeCloseTo(fitWidth, 0);

    // Keyboard: the file region takes focus and End reaches the last page.
    const body = viewer.getByTestId("attachment-viewer-body");
    await body.focus();
    await page.keyboard.press("End");
    await expect(count).toHaveText(`Page ${PDF_PAGES} of ${PDF_PAGES}`);
    await expect(pageN(PDF_PAGES)).toHaveAttribute("data-drawn", "drawn");

    await viewer.getByRole("button", { name: "Back to card" }).click();
    await expect(viewer).toBeHidden();
    await expect(detail).toBeVisible();
    await expect(chip).toBeFocused();

    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});

test("serves pdf.js its data files from the app, and never the GPL font it carries", async ({
  page,
}) => {
  const head = async (path: string) => {
    const res = await page.request.get(path);
    return {
      type: res.headers()["content-type"] ?? "",
      start: (await res.body()).subarray(0, 4).toString("latin1"),
    };
  };
  // A Foxit font, a character map and the no-WebAssembly image decoder.
  const foxit = await head("/pdfjs/standard_fonts/FoxitSymbol.pfb");
  expect(foxit.type).toBe("application/octet-stream");
  expect((await head("/pdfjs/cmaps/UniJIS-UTF16-H.bcmap")).type).toBe(
    "application/octet-stream",
  );
  expect((await head("/pdfjs/wasm/openjpeg_nowasm_fallback.js")).type).toBe(
    "text/javascript",
  );
  // Liberation Sans is GPL. A TrueType file starts with these four bytes;
  // whatever answers at its path must not be one.
  for (const gpl of [
    "/pdfjs/standard_fonts/LiberationSans-Regular.ttf",
    "/pdfjs/standard_fonts/LiberationSans-Bold.ttf",
    "/pdfjs/standard_fonts/LICENSE_LIBERATION",
  ]) {
    const got = await head(gpl);
    expect(got.type, gpl).not.toMatch(/font|octet-stream/);
    expect(got.start, gpl).not.toBe("\x00\x01\x00\x00");
    expect(got.start, gpl).not.toBe("LICE");
  }
  // Nothing outside the declared folders is reachable through the route.
  const outside = await head("/pdfjs/wasm/..%2Fpackage.json");
  expect(outside.start).not.toBe('{\n  "');
});

/**
 * How far the part of any page that can be seen reaches above the bottom of
 * the PDF controls, in CSS pixels; zero when no page shows over or above
 * them. A page showing there reads as a stray strip of text by the page
 * count.
 */
function pageAboveControls(viewer: Locator): Promise<number> {
  return viewer.evaluate((root) => {
    const body = root
      .querySelector('[data-testid="attachment-viewer-body"]')
      ?.getBoundingClientRect();
    const bar = root.querySelector('[role="toolbar"]')?.getBoundingClientRect();
    if (!body || !bar) return Number.NaN;
    let worst = 0;
    let seen = 0;
    for (const page of root.querySelectorAll("[data-pdf-page]")) {
      const box = page.getBoundingClientRect();
      // Only the part the file region does not clip can be seen.
      const top = Math.max(box.top, body.top);
      if (Math.min(box.bottom, body.bottom) <= top) continue;
      seen += 1;
      worst = Math.max(worst, bar.bottom - top);
    }
    // No page on screen would make the answer empty, not clean.
    return seen === 0 ? Number.NaN : worst;
  });
}

/**
 * How many pixels in the first rows of the PDF controls are not the viewer's
 * own background. Boxes cannot see this: when the viewer sits on a part
 * pixel, a page can paint into the row the controls start in while every box
 * still says they touch.
 */
async function inkAboveControls(page: Page, viewer: Locator): Promise<number> {
  const strip = await viewer.evaluate((root) => {
    const bar = root.querySelector('[role="toolbar"]')?.getBoundingClientRect();
    if (!bar) return null;
    return {
      // Clear of rounded corners; the rows sit in the controls' padding,
      // above anything they draw.
      x: Math.ceil(bar.left) + 8,
      y: Math.floor(bar.top),
      width: Math.floor(bar.width) - 16,
      height: 3,
      background: getComputedStyle(root).backgroundColor,
    };
  });
  if (strip === null) return Number.NaN;
  const { background, ...clip } = strip;
  const shot = (await page.screenshot({ clip })).toString("base64");
  return page.evaluate(
    async ({ shot, background }) => {
      const image = new Image();
      image.src = `data:image/png;base64,${shot}`;
      await image.decode();
      const canvas = document.createElement("canvas");
      canvas.width = image.naturalWidth;
      canvas.height = image.naturalHeight;
      const ctx = canvas.getContext("2d");
      if (!ctx) return Number.NaN;
      // The same canvas turns the CSS colour into the bytes to compare with.
      ctx.fillStyle = background;
      ctx.fillRect(0, 0, 1, 1);
      const want = ctx.getImageData(0, 0, 1, 1).data;
      ctx.drawImage(image, 0, 0);
      const { data } = ctx.getImageData(0, 0, canvas.width, canvas.height);
      let off = 0;
      for (let i = 0; i < data.length; i += 4) {
        if (
          Math.abs(data[i] - want[0]) > 3 ||
          Math.abs(data[i + 1] - want[1]) > 3 ||
          Math.abs(data[i + 2] - want[2]) > 3
        ) {
          off += 1;
        }
      }
      return off;
    },
    { shot, background },
  );
}

/** How many clearly dark pixels the page's picture holds. */
function inkOn(pdfPage: Locator): Promise<number> {
  return pdfPage.locator("canvas").evaluate((canvas: HTMLCanvasElement) => {
    const ctx = canvas.getContext("2d");
    if (!ctx) return 0;
    const { data } = ctx.getImageData(0, 0, canvas.width, canvas.height);
    let dark = 0;
    for (let i = 0; i < data.length; i += 4) {
      if (data[i + 3] > 200 && data[i] + data[i + 1] + data[i + 2] < 200) {
        dark += 1;
      }
    }
    return dark;
  });
}
