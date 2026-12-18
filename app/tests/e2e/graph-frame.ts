import { graphLayoutFor } from "../../src/features/graph/graphLayout";
import { expect, type Locator, type Page } from "./protocol-capture";

/**
 * Opens the ingest form. The graph lays out by its own width
 * (`graphLayout.ts`): in the narrow and phone bands the form is a box behind
 * the bar's "Ingest a repository" button. The wide dock shows only the path
 * row until focus enters the form.
 */
export async function openIngest(page: Page): Promise<void> {
  await expect(page.getByTestId("graph-frame")).toBeVisible({
    timeout: 30_000,
  });
  const bar = page.getByRole("toolbar", { name: "Graph boxes" });
  if ((await bar.count()) === 0) {
    await page
      .getByRole("textbox", { name: "Repository path to ingest" })
      .focus();
    return;
  }
  // A running ingest adds its state to the name.
  const button = bar.getByRole("button", { name: /^Ingest a repository/ });
  if ((await button.getAttribute("aria-expanded")) !== "true")
    await button.click();
  await expect(button).toHaveAttribute("aria-expanded", "true");
}

/**
 * The canvas fills the frame's canvas area to the viewport's right and bottom
 * edges: right of the docked column and under the search row in the wide
 * band, under the bar in the narrow and phone bands (`graphLayout.ts`).
 */
export async function expectCanvasFillsItsArea(
  page: Page,
  root: Locator,
): Promise<void> {
  const viewport = page.viewportSize();
  expect(viewport).not.toBeNull();
  if (viewport === null) return;
  const band = graphLayoutFor(viewport.width, viewport.height).band;
  await expect(page.getByTestId("graph-frame")).toHaveAttribute(
    "data-graph-band",
    band,
  );
  const above = await page
    .getByTestId(band === "wide" ? "graph-search-row" : "graph-bar")
    .boundingBox();
  const dock =
    band === "wide" ? await page.getByTestId("graph-dock").boundingBox() : null;
  if (!above || (band === "wide" && !dock))
    throw new Error("Missing graph controls");
  const left = dock ? dock.x + dock.width : 0;
  const top = above.y + above.height;
  // At 360×640 allow 160 px for the wrapped 157 px bar. One row needs
  // only 69 px on tablet and 53 px on desktop; reserve at most a tenth.
  const minimumHeightShare = band === "phone" ? 0.75 : 0.9;
  for (const surface of [
    root,
    root.getByTestId("cosmos-graph").locator("canvas"),
  ]) {
    const box = await surface.boundingBox();
    if (!box) throw new Error(`Missing graph surface: ${surface}`);
    expect(Math.abs(box.x - left)).toBeLessThanOrEqual(1);
    expect(Math.abs(box.y - top)).toBeLessThanOrEqual(1);
    expect(Math.abs(box.x + box.width - viewport.width)).toBeLessThanOrEqual(1);
    expect(Math.abs(box.y + box.height - viewport.height)).toBeLessThanOrEqual(
      1,
    );
    expect(box.height).toBeGreaterThanOrEqual(
      viewport.height * minimumHeightShare,
    );
  }
  const overflow = await root.evaluate((el) =>
    [document.documentElement, el].map((node) => [
      node.scrollWidth - node.clientWidth,
      node.scrollHeight - node.clientHeight,
    ]),
  );
  expect(overflow).toEqual([
    [0, 0],
    [0, 0],
  ]);
}
