import type { Locator } from "@playwright/test";
import { pressTab } from "./focus-tab";
import { expect, test } from "./strict-page";

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const FIXTURE_LABEL =
  "Illustrative six-node example. Not corpus or board evidence. No recorded times.";

test.skip(
  ({ viewport }) => viewport?.width !== 1280 || viewport?.height !== 800,
  "This browser comparison needs the 1280 by 800 desktop viewport",
);

async function inspectionState(root: Locator) {
  return root.evaluate((element) => {
    const canvas = element.querySelector<HTMLCanvasElement>(
      '[data-testid="cosmos-graph"] canvas',
    );
    const inspector = element.querySelector<HTMLElement>(
      'section[aria-label="Node inspection"]',
    );
    if (!canvas || !inspector) throw new Error("Canvas or inspector absent");
    const box = (node: Element) => {
      const { x, y, width, height } = node.getBoundingClientRect();
      return { x, y, width, height };
    };
    const cameraWindow = window as Window & {
      __hyllaInspectionCamera?: () => {
        x: number;
        y: number;
        k: number;
      } | null;
      __hyllaCosmos?: {
        rendererGeneration: number;
        getPointScreenPosition(id: string): { x: number; y: number } | null;
      };
    };
    const canvasBox = box(canvas);
    const points = [
      "goal",
      "work",
      "inspect",
      "neighbors",
      "reference",
      "wait",
    ].map((id) => {
      const point = cameraWindow.__hyllaCosmos?.getPointScreenPosition(id);
      return {
        id,
        point: point
          ? { x: canvasBox.x + point.x, y: canvasBox.y + point.y }
          : null,
      };
    });
    return {
      viewport: { width: innerWidth, height: innerHeight },
      layout: inspector.dataset.layout,
      heading: inspector.querySelector("h2")?.textContent,
      selected: [
        ...element.querySelectorAll('details button[aria-pressed="true"]'),
      ].map((button) => button.textContent?.trim()),
      content: inspector.textContent,
      root: box(element),
      canvas: canvasBox,
      inspector: box(inspector),
      camera: cameraWindow.__hyllaInspectionCamera?.() ?? null,
      generation: cameraWindow.__hyllaCosmos?.rendererGeneration,
      points,
    };
  });
}

test("browser preview retains the illustrative inspector pair across the whole main area", async ({
  page,
  request,
}, testInfo) => {
  // The preview page is built only with this switch on; without it the graph
  // itself shows. Card tests-full-matrix-reds-that-are-test-faults-2026-11-14.
  test.skip(
    process.env.VITE_GRAPH_INSPECTION_COMPARISON !== "true",
    "the comparison preview is built only with VITE_GRAPH_INSPECTION_COMPARISON=true",
  );
  const backend = await request.get(`http://${BACKEND}/graph_stats`);
  expect(backend.ok()).toBe(true);
  await page.goto("/graph.html?inspection=compare");
  const root = page.getByTestId("node-inspection-comparison");
  await expect(root.getByText(FIXTURE_LABEL, { exact: true })).toBeVisible();
  await expect(root.getByRole("heading", { level: 1 })).toHaveText(
    "Node inspection · browser preview only",
  );
  await page.waitForFunction(
    () =>
      (window as Window & { __hyllaCosmos?: { ready: boolean } }).__hyllaCosmos
        ?.ready === true,
    undefined,
    { timeout: 30_000 },
  );
  await expect(
    root.getByRole("status").filter({ hasText: /^Renderer ready$/ }),
  ).toHaveCount(1);
  await expect(page.locator("#main-tabs")).toHaveCount(0);
  await expect(page.getByRole("separator")).toHaveCount(0);
  const inspector = root.getByRole("region", {
    name: "Node inspection",
    exact: true,
  });
  await inspector.locator("summary").click();
  await expect(inspector.locator("details button")).toHaveCount(6);
  await inspector
    .getByRole("button", {
      name: "Child work order: Build node inspection pair",
      exact: true,
    })
    .click();
  await inspector.locator("summary").click();
  await expect(inspector.getByRole("heading", { level: 2 })).toHaveText(
    "Build node inspection pair",
  );
  await expect
    .poll(async () => (await inspectionState(root)).camera)
    .not.toBeNull();
  const before = await inspectionState(root);
  expect(before.selected).toEqual([
    "Child work order: Build node inspection pair",
  ]);
  if (!before.camera) throw new Error("Settled comparison camera absent");
  expect(
    [before.camera.x, before.camera.y, before.camera.k].every(Number.isFinite),
  ).toBe(true);
  expect(before.camera.k).toBeGreaterThan(0);
  const canvas = root.locator('[data-testid="cosmos-graph"] canvas');
  const canvasIdentity = await canvas.elementHandle();
  if (!canvasIdentity) throw new Error("Comparison canvas absent");
  const evidence = [];
  for (const [layout, name] of [
    ["rail", "A · Side rail"],
    ["tray", "B · Bottom tray"],
  ] as const) {
    const layoutButton = root.getByRole("button", { name, exact: true });
    await layoutButton.click();
    await expect(inspector).toHaveAttribute("data-layout", layout);
    await expect(layoutButton).toHaveAttribute("aria-pressed", "true");
    await expect
      .poll(async () => (await inspectionState(root)).camera)
      .toEqual(before.camera);
    const current = await inspectionState(root);
    expect(current.viewport).toEqual({ width: 1280, height: 800 });
    expect(current.root).toEqual({ x: 0, y: 0, width: 1280, height: 800 });
    expect(current.canvas.x).toBe(0);
    expect(current.canvas.width).toBe(1280);
    expect(current.canvas.y + current.canvas.height).toBe(800);
    for (const key of [
      "heading",
      "selected",
      "content",
      "root",
      "canvas",
      "camera",
      "generation",
      "points",
    ] as const)
      expect(current[key]).toEqual(before[key]);
    expect(
      await canvas.evaluate(
        (node, original) => node === original,
        canvasIdentity,
      ),
    ).toBe(true);
    for (const name of ["Search", "HUD", "Concepts"]) {
      await expect(
        root
          .getByRole("group", { name: "Graph panels" })
          .getByRole("button", { name, exact: true }),
      ).toHaveAttribute("aria-expanded", "false");
    }
    await expect(root.getByTestId("graph-hud")).toHaveCount(0);
    await expect(root.getByTestId("concept-pane")).toHaveCount(0);
    await expect(
      root.getByRole("region", { name: "Search the graph" }),
    ).toHaveCount(0);
    const point = { x: current.canvas.x + 20, y: current.canvas.y + 70 };
    expect(
      await canvas.evaluate(
        (node, position) =>
          document.elementFromPoint(position.x, position.y) === node,
        point,
      ),
    ).toBe(true);
    // Every fixture point, including the selected chain, must remain uncovered.
    for (const item of current.points) {
      expect(item.point, item.id).not.toBeNull();
      if (!item.point) throw new Error(`Missing fixture point: ${item.id}`);
      expect(item.point.x).toBeGreaterThan(current.canvas.x);
      expect(item.point.x).toBeLessThan(
        current.canvas.x + current.canvas.width,
      );
      expect(item.point.y).toBeGreaterThan(current.canvas.y);
      expect(item.point.y).toBeLessThan(
        current.canvas.y + current.canvas.height,
      );
      expect(
        await canvas.evaluate(
          (node, position) =>
            document.elementFromPoint(position.x, position.y) === node,
          item.point,
        ),
        item.id,
      ).toBe(true);
    }
    await inspector
      .getByRole("button", { name: "Clear selection", exact: true })
      .click({ trial: true });
    const direction = inspector.getByRole("combobox", { name: /^Direction/ });
    await direction.scrollIntoViewIfNeeded();
    await direction.focus();
    await expect(direction).toBeFocused();
    await pressTab(page);
    await expect(
      inspector
        .getByRole("group", { name: "Chain steps" })
        .getByRole("button", { name: "1", exact: true }),
    ).toBeFocused();
    const connected = inspector
      .getByRole("list", { name: "Connected nodes", exact: true })
      .getByRole("button");
    expect(await connected.count()).toBeGreaterThan(0);
    await connected.first().scrollIntoViewIfNeeded();
    await connected.first().click({ trial: true });
    await layoutButton.focus();
    const screenshot = testInfo.outputPath(`browser-1280-full-${layout}.png`);
    await page.screenshot({ path: screenshot });
    await testInfo.attach(`browser-1280-full-${layout}`, {
      path: screenshot,
      contentType: "image/png",
    });
    evidence.push({
      ...current,
      point,
      screenshot,
      inspectorKeyboardReachable: true,
    });
  }
  await testInfo.attach("browser-1280-full-comparison", {
    body: JSON.stringify(
      {
        claim:
          "Browser preview only. Standalone graph fills the main area; no Welcome or tab stack beside it. Not native acceptance. Native focus defect remains unproven here.",
        fixture: FIXTURE_LABEL,
        cameraObservation: "comparison-only settled camera observer",
        layouts: evidence,
      },
      null,
      2,
    ),
    contentType: "application/json",
  });
});
