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
  const box = await root.boundingBox();
  const above = await page
    .getByTestId(band === "wide" ? "graph-search-row" : "graph-bar")
    .boundingBox();
  const dock =
    band === "wide" ? await page.getByTestId("graph-dock").boundingBox() : null;
  expect(box).not.toBeNull();
  expect(above).not.toBeNull();
  if (box === null || above === null) return;
  expect(box.x).toBeLessThanOrEqual(
    (dock === null ? 0 : dock.x + dock.width) + 1,
  );
  expect(box.y).toBeLessThanOrEqual(above.y + above.height + 1);
  expect(box.x + box.width).toBeGreaterThanOrEqual(viewport.width - 1);
  expect(box.y + box.height).toBeGreaterThanOrEqual(viewport.height - 1);
}
