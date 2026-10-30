import type { Page } from "@playwright/test";
import { expect, test } from "./strict-page";
import { installTauriStub } from "./tauri-stub";

/**
 * A MARKED PDF COPY IN THE SEND SHEET (DL-577): the sheet shows the copy's
 * first page, drawn by the real pdf.js from a real PDF's bytes
 * (`mount/markupSheet.tsx`). The unit test stands in for pdf.js at its one
 * seam; this is the real engine on a real canvas.
 */

async function mount(page: Page, blank: boolean): Promise<void> {
  await installTauriStub(page);
  await page.goto("/kanban.html", { waitUntil: "load" });
  await page.addScriptTag({
    type: "module",
    content: `import { mountMarkupSheet } from "/tests/e2e/mount/markupSheet.tsx"; mountMarkupSheet(${blank});`,
  });
  await expect(page.getByTestId("markup-sheet")).toBeVisible({
    timeout: 30_000,
  });
}

/** How many of the page canvas's pixels are painted, and its size. */
async function painted(
  page: Page,
): Promise<{ inked: number; width: number; height: number }> {
  const canvas = page.getByRole("img", {
    name: "Marked copy twelve-pages-markup.pdf, page 1",
  });
  await expect(canvas).toBeVisible({ timeout: 30_000 });
  return canvas.evaluate((el) => {
    const c = el as HTMLCanvasElement;
    const data = c.getContext("2d")?.getImageData(0, 0, c.width, c.height).data;
    let inked = 0;
    for (let i = 0; data !== undefined && i < data.length; i += 4) {
      if ((data[i + 3] ?? 0) > 0) inked += 1;
    }
    return { inked, width: c.width, height: c.height };
  });
}

test("a PDF copy shows its first page, drawn by the real pdf.js", async ({
  page,
}, info) => {
  test.skip(
    !info.project.name.endsWith("375x667"),
    "the sheet is the phone's; judged once, at the phone's size",
  );
  await page.setViewportSize({ width: 375, height: 667 });

  // The check itself first: a canvas sized as a page and never painted reads
  // as blank, so a pass below is the page drawn, not the canvas there.
  await mount(page, true);
  const blank = await painted(page);
  expect(blank.width * blank.height, "a sized canvas").toBeGreaterThan(0);
  expect(blank.inked, "an unpainted canvas").toBe(0);

  await mount(page, false);
  await expect
    .poll(async () => (await painted(page)).inked, { timeout: 30_000 })
    .toBeGreaterThan(0);
  const drawn = await painted(page);
  // Most of a page is its white paper: pdf.js paints the whole page.
  expect(drawn.inked / (drawn.width * drawn.height)).toBeGreaterThan(0.9);
  await expect(page.getByText("Can't show")).toHaveCount(0);
  const dir = process.env.HYLLA_E2E_EVIDENCE_DIR;
  await page.screenshot({
    path:
      dir === undefined
        ? info.outputPath("look-375x667-markup-pdf-copy.png")
        : `${dir}/look-375x667-markup-pdf-copy.png`,
  });
});
