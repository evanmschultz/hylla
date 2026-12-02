import type { Locator, Page, Response } from "@playwright/test";
import { assertClean, render, scan } from "./a11y-scan";
import { BACKEND_ADDR, backendRoute } from "./backend";
import { ingestStandalone, makeStandaloneRepo } from "./standalone-repo";
import { expect, test } from "./strict-page";
import { GRAPH_ROUTES, installTauriShellBridge } from "./tauri-shell-bridge";

/**
 * The graph pane's Flow layout, end to end: the standalone graph route with
 * the desktop's IPC bridged to the live devserver, so every flow, search and
 * node read is the core's own answer over the seeded fixture crate.
 *
 * The fixture's chain is `report -> pricing -> inventory`, so
 * `discounted_total` has a caller (`build`) and callees (`apply`,
 * `total_cents`), and `summarize` calls `build`.
 *
 * Two things the shared bridge does not do are added here, beside it: the
 * app's `settings` store is kept in the page's local storage, so a reload
 * reads the layout and the mode the page saved, as the desktop's settings.db
 * would; and the node read for the info box, whose GET carries a scope and an
 * id, goes to the devserver's `/node`.
 *
 * Every test runs once, at the wide desktop size; the keyboard test walks
 * three sizes itself. Pinning and the info box's buttons are left to their own
 * specs.
 */

const SEED = { artifact_id: "hylla-fixture/e2e-seed", branch: "main" };
const GRAPH_URL = `/graph.html?artifact_id=${SEED.artifact_id}&branch=${SEED.branch}`;

/** A second artifact, owned by this file alone, for the scope change. */
const OTHER = { artifact_id: "graph-code-flow-e2e-other", branch: "main" };

const WIDE = "desktop-1280x800";

/** The reason every test here that waits on a product fix carries. */
const FIXME =
  "turn back on and fix once the feature is built; card d228f48d-e26d-43f5-97c4-fe0f69f571a8";

const PICK_A_NODE =
  "Pick a node to trace its flow: search for it, or pick it in the Graph layout.";

/** Where the page keeps the app's settings store across reloads. */
const KEPT_KEY = "__e2e.graph-code-flow.settings";

/** One flow read the page sent: its focus and its mode. */
interface FlowRead {
  readonly focus: string;
  readonly mode: string;
}

/** The parts of a flow answer this spec reads. */
interface FlowAnswer {
  readonly focus: string;
  readonly nodes: ReadonlyArray<{
    readonly id: string;
    readonly name: string;
    readonly column: number;
  }>;
}

type Invoke = (
  cmd: string,
  payload?: unknown,
  options?: unknown,
) => Promise<unknown>;

/**
 * Runs in the page after the bridge's own script: keeps the settings store in
 * local storage and answers the node read from the devserver. Every other
 * command goes to the bridge.
 */
function keepSettingsAndReadNodes([base, keptKey]: [string, string]): void {
  const internals = (
    window as unknown as { __TAURI_INTERNALS__: { invoke: Invoke } }
  ).__TAURI_INTERNALS__;
  const bridge = internals.invoke;
  const kept = (): Record<string, unknown> =>
    JSON.parse(window.localStorage.getItem(keptKey) ?? "{}");
  const keep = (values: Record<string, unknown>) =>
    window.localStorage.setItem(keptKey, JSON.stringify(values));
  internals.invoke = async (cmd, payload = {}, options) => {
    const args = payload as Record<string, unknown>;
    if (cmd.startsWith("hylla_app_store_") && args.store === "settings") {
      const values = kept();
      const key = String(args.key);
      switch (cmd) {
        case "hylla_app_store_get":
          return values[key] ?? null;
        case "hylla_app_store_set":
          values[key] = args.value;
          keep(values);
          return null;
        case "hylla_app_store_delete": {
          const had = key in values;
          delete values[key];
          keep(values);
          return had;
        }
        case "hylla_app_store_entries":
          return Object.entries(values);
      }
    }
    if (cmd === "hylla_node_detail") {
      const url = new URL("/node", `http://${base}`);
      const scope = args.scope as {
        Artifact?: { artifact_id: string; branch: string };
      } | null;
      if (scope?.Artifact !== undefined) {
        url.searchParams.set("artifact_id", scope.Artifact.artifact_id);
        url.searchParams.set("branch", scope.Artifact.branch);
      }
      url.searchParams.set("id", String(args.id));
      const res = await fetch(url);
      if (!res.ok) throw new Error(`${res.status} /node: ${await res.text()}`);
      return res.json();
    }
    return bridge(cmd, payload, options);
  };
}

const isFlowRead = (method: string, url: string): boolean =>
  method === "POST" && new URL(url).pathname === "/flow_view";

/** Installs the bridge and starts counting the flow reads the page sends. */
async function bridged(page: Page): Promise<FlowRead[]> {
  await installTauriShellBridge(page, BACKEND_ADDR, GRAPH_ROUTES);
  await page.addInitScript(keepSettingsAndReadNodes, [
    BACKEND_ADDR,
    KEPT_KEY,
  ] as [string, string]);
  const reads: FlowRead[] = [];
  page.on("request", (request) => {
    if (!isFlowRead(request.method(), request.url())) return;
    const body = request.postDataJSON() as {
      request: { focus: string; mode: string };
    };
    reads.push({ focus: body.request.focus, mode: body.request.mode });
  });
  return reads;
}

/** The graph route, bridged, with the flow reads counted. */
async function openGraph(page: Page): Promise<FlowRead[]> {
  const reads = await bridged(page);
  await page.goto(GRAPH_URL);
  return reads;
}

/** The next flow answer the page receives. */
function nextAnswer(page: Page): Promise<FlowAnswer> {
  return page
    .waitForResponse(
      (r: Response) => isFlowRead(r.request().method(), r.url()),
      { timeout: 30_000 },
    )
    .then(async (r) => {
      expect(r.ok(), `flow read failed: ${r.status()}`).toBe(true);
      return (await r.json()) as FlowAnswer;
    });
}

const escaped = (text: string) => text.replace(/[.*+?^$|()[\]{}\\]/g, "\\$&");

const layoutChoice = (page: Page, name: "Graph" | "Flow"): Locator =>
  page
    .getByRole("radiogroup", { name: "Layout" })
    .getByRole("radio", { name, exact: true });

const edgesChoice = (page: Page, name: string): Locator =>
  page
    .getByRole("radiogroup", { name: "Edges" })
    .getByRole("radio", { name, exact: true });

const drawing = (page: Page): Locator =>
  page.getByRole("region", { name: "Code flow" });

/** The box that names `name`, selected or not. */
const box = (page: Page, name: string): Locator =>
  drawing(page).getByRole("button", {
    name: new RegExp(`^${escaped(name)}(, |$)`),
  });

/** The names the drawn boxes carry, sorted. */
async function drawnNames(page: Page): Promise<string[]> {
  return drawing(page)
    .locator("[data-flow-node]")
    .evaluateAll((els) =>
      els
        .map((el) => (el.getAttribute("aria-label") ?? "").split(", ")[0])
        .sort(),
    );
}

/** Waits until the drawing holds exactly the answer's nodes. */
async function drawnFor(page: Page, answer: FlowAnswer): Promise<void> {
  const want = answer.nodes.map((n) => n.name).sort();
  await expect.poll(() => drawnNames(page), { timeout: 30_000 }).toEqual(want);
}

const idOf = (answer: FlowAnswer, name: string): string => {
  const node = answer.nodes.find((n) => n.name === name);
  if (node === undefined)
    throw new Error(`${name} is not in the flow of ${answer.focus}`);
  return node.id;
};

/** Picks the hit named `name` in the graph's search. */
async function searchPick(page: Page, name: string): Promise<void> {
  await page.getByLabel("Search query").fill(name);
  await page
    .getByRole("list", { name: "Search results" })
    .getByRole("button", {
      name: new RegExp(`^${escaped(name)}, code\\.function_item, `),
    })
    .click();
}

/** Chooses Flow and draws the flow of `name`, picked by search. */
async function flowOf(page: Page, name: string): Promise<FlowAnswer> {
  await layoutChoice(page, "Flow").click();
  await expect(layoutChoice(page, "Flow")).toBeChecked();
  const answer = nextAnswer(page);
  await searchPick(page, name);
  const drawn = await answer;
  await drawnFor(page, drawn);
  return drawn;
}

/** Holds every flow read until `release` is called. */
async function holdFlowReads(page: Page): Promise<{ release(): void }> {
  let release = () => {};
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route(backendRoute("/flow_view"), async (route) => {
    if (route.request().method() === "POST") await gate;
    await route.fallback();
  });
  return { release: () => release() };
}

/**
 * Records the fewest boxes the page ever shows from now on: every change to
 * the document is counted as it is made, so a commit of an empty drawing
 * between two drawings is seen whenever it happens.
 */
async function countLeastBoxes(page: Page): Promise<() => Promise<number>> {
  await page.evaluate(() => {
    const w = window as unknown as { __e2eLeastBoxes: number };
    const count = () => {
      w.__e2eLeastBoxes = Math.min(
        w.__e2eLeastBoxes,
        document.querySelectorAll("[data-flow-node]").length,
      );
    };
    w.__e2eLeastBoxes = Number.POSITIVE_INFINITY;
    count();
    new MutationObserver(count).observe(document.body, {
      childList: true,
      subtree: true,
    });
  });
  return () =>
    page.evaluate(
      () => (window as unknown as { __e2eLeastBoxes: number }).__e2eLeastBoxes,
    );
}

/**
 * Goes in to `name` by `goIn` with the read held: exactly one read, the
 * last drawing on screen until the new one, never an empty one between.
 */
async function goesInKeepingTheDrawing(
  page: Page,
  reads: FlowRead[],
  from: FlowAnswer,
  name: string,
  goIn: (target: Locator) => Promise<void>,
): Promise<void> {
  const target = idOf(from, name);
  const before = reads.length;
  const held = await holdFlowReads(page);
  const least = await countLeastBoxes(page);
  const answer = nextAnswer(page);
  await goIn(box(page, name));
  await expect.poll(() => reads.length).toBe(before + 1);
  expect(reads[before]).toEqual({ focus: target, mode: "calls" });
  // The read is held: the drawing it replaces is still the one on screen.
  expect(await drawnNames(page)).toEqual(from.nodes.map((n) => n.name).sort());
  held.release();
  const next = await answer;
  expect(next.focus).toBe(target);
  await drawnFor(page, next);
  expect(await least()).toBeGreaterThan(0);
  expect(reads).toHaveLength(before + 1);
}

/** The screen rect of every drawn box, by its index. */
async function boxRects(page: Page): Promise<Record<string, number[]>> {
  return drawing(page)
    .locator("[data-flow-node]")
    .evaluateAll((els) =>
      Object.fromEntries(
        els.map((el) => {
          const r = el.getBoundingClientRect();
          return [
            el.getAttribute("data-flow-node") ?? "",
            [r.x, r.y, r.width, r.height],
          ];
        }),
      ),
    );
}

/** Tabs until focus is inside `group`; bounded. */
async function tabInto(
  page: Page,
  group: Locator,
  back = false,
): Promise<void> {
  for (let i = 0; i < 80; i += 1) {
    await page.keyboard.press(back ? "Shift+Tab" : "Tab");
    if (await group.evaluate((el) => el.contains(document.activeElement)))
      return;
  }
  throw new Error("Tab never reached the group");
}

/** The words of the item that has focus in `group`; empty when none. */
const focusedIn = (group: Locator): Promise<string> =>
  group.evaluate((el) =>
    el.contains(document.activeElement)
      ? (document.activeElement?.textContent?.trim() ?? "")
      : "",
  );

test.describe("the graph pane's Flow layout", () => {
  test.describe.configure({ timeout: 120_000 });

  test.beforeEach(({ page: _page }, testInfo) => {
    test.skip(
      testInfo.project.name !== WIDE,
      "the flow behaves the same at every size; the keyboard test walks the sizes itself",
    );
  });

  test("Flow stays chosen across a reload", async ({ page }) => {
    await openGraph(page);
    await layoutChoice(page, "Flow").click();
    await expect(layoutChoice(page, "Flow")).toBeChecked();
    await expect
      .poll(() =>
        page.evaluate(
          (key) =>
            JSON.parse(localStorage.getItem(key) ?? "{}")["graph.layout"],
          KEPT_KEY,
        ),
      )
      .toBe("flow");
    await page.reload();
    await expect(layoutChoice(page, "Flow")).toBeChecked();
    await expect(layoutChoice(page, "Graph")).not.toBeChecked();
    await expect(page.getByTestId("graph-flow-root")).toBeVisible();
  });

  test("with nothing picked it asks for a node and reads no flow", async ({
    page,
  }) => {
    const reads = await openGraph(page);
    await layoutChoice(page, "Flow").click();
    await expect(page.getByText(PICK_A_NODE)).toBeVisible();
    // A head poll after the line shows: the pane has had its turn to read.
    await page.waitForResponse(
      (r) => new URL(r.url()).pathname === "/graph_head",
      { timeout: 30_000 },
    );
    await expect(page.getByText(PICK_A_NODE)).toBeVisible();
    expect(reads).toEqual([]);
    await expect(drawing(page)).toHaveCount(0);
  });

  test("a search pick draws the flow centred on it, callers before it and callees after", async ({
    page,
  }) => {
    const reads = await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    const focusId = idOf(answer, "discounted_total");
    expect(reads).toEqual([{ focus: focusId, mode: "calls" }]);
    expect(answer.focus).toBe(focusId);
    const focus = box(page, "discounted_total");
    await expect(focus).toHaveAttribute("aria-current", "true");

    const at = answer.nodes.find((n) => n.id === focusId)?.column ?? 0;
    const callers = answer.nodes.filter((n) => n.column < at);
    const callees = answer.nodes.filter((n) => n.column > at);
    expect(callers.map((n) => n.name)).toContain("build");
    expect(callees.map((n) => n.name)).toEqual(
      expect.arrayContaining(["apply", "total_cents"]),
    );
    // The flow runs left to right: callers left of the focus, callees right.
    const centre = await focus.boundingBox();
    expect(centre).not.toBeNull();
    if (centre === null) return;
    for (const node of callers) {
      const r = await box(page, node.name).boundingBox();
      expect(r, node.name).not.toBeNull();
      if (r !== null)
        expect(r.x + r.width, node.name).toBeLessThanOrEqual(centre.x);
    }
    for (const node of callees) {
      const r = await box(page, node.name).boundingBox();
      expect(r, node.name).not.toBeNull();
      if (r !== null)
        expect(r.x, node.name).toBeGreaterThanOrEqual(centre.x + centre.width);
    }
  });

  test("one click selects a box and shows it in the info box, with no new read", async ({
    page,
  }) => {
    const reads = await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    const before = reads.length;
    await box(page, "build").click();
    await expect(box(page, "build")).toHaveAttribute("aria-current", "true");
    await expect(box(page, "discounted_total")).not.toHaveAttribute(
      "aria-current",
      "true",
    );
    const info = page.getByRole("region", { name: "Node detail" });
    await expect(info.getByTestId("node-detail-id")).toHaveText(
      idOf(answer, "build"),
    );
    expect(reads).toHaveLength(before);
    await drawnFor(page, answer);
  });

  test("a callee box beside the info box takes a click", async ({ page }) => {
    // Product fault: the info box lies over the right of the drawing, and the
    // drawing is fitted under it, so the callees' column is covered at
    // 1280x800 and a click on a callee box lands on the info box.
    test.fixme(true, FIXME);
    const reads = await openGraph(page);
    await flowOf(page, "discounted_total");
    const before = reads.length;
    await box(page, "apply").click({ timeout: 5_000 });
    await expect(box(page, "apply")).toHaveAttribute("aria-current", "true");
    expect(reads).toHaveLength(before);
  });

  test("Enter on a selected box goes in with one read and keeps the last drawing until the new one", async ({
    page,
  }) => {
    const reads = await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    await box(page, "build").click();
    await expect(box(page, "build")).toHaveAttribute("aria-current", "true");
    await expect(box(page, "build")).toBeFocused();
    await goesInKeepingTheDrawing(page, reads, answer, "build", async () => {
      await page.keyboard.press("Enter");
    });
  });

  test("a double click on a box goes in with one read and keeps the last drawing until the new one", async ({
    page,
  }) => {
    const reads = await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    await goesInKeepingTheDrawing(page, reads, answer, "build", (target) =>
      target.dblclick(),
    );
  });

  test("a search pick re-centres, also on a box clicked before in the pane", async ({
    page,
  }) => {
    const reads = await openGraph(page);
    const first = await flowOf(page, "discounted_total");
    await box(page, "build").click();
    await expect(box(page, "build")).toHaveAttribute("aria-current", "true");
    const buildId = idOf(first, "build");

    let answer = nextAnswer(page);
    await searchPick(page, "summarize");
    const second = await answer;
    await drawnFor(page, second);
    expect(reads.at(-1)).toEqual({
      focus: idOf(second, "summarize"),
      mode: "calls",
    });

    answer = nextAnswer(page);
    await searchPick(page, "build");
    const third = await answer;
    expect(third.focus).toBe(buildId);
    await drawnFor(page, third);
    expect(reads.at(-1)).toEqual({ focus: buildId, mode: "calls" });
    await expect(box(page, "build")).toHaveAttribute("aria-current", "true");
  });

  test("a search pick of the box just clicked in the pane re-centres on it", async ({
    page,
  }) => {
    // Product fault: the pick selects the node already selected, so the
    // store does not change, the focus stays and no flow read is made.
    test.fixme(true, FIXME);
    const reads = await openGraph(page);
    const first = await flowOf(page, "discounted_total");
    await box(page, "build").click();
    await expect(box(page, "build")).toHaveAttribute("aria-current", "true");
    const before = reads.length;
    const answer = nextAnswer(page);
    await searchPick(page, "build");
    const next = await answer;
    expect(next.focus).toBe(idOf(first, "build"));
    await drawnFor(page, next);
    expect(reads.slice(before)).toEqual([
      { focus: idOf(first, "build"), mode: "calls" },
    ]);
  });

  test("the Edges choice reads once in its mode around the same focus, and is kept", async ({
    page,
  }) => {
    const reads = await openGraph(page);
    const calls = await flowOf(page, "discounted_total");
    const focusId = idOf(calls, "discounted_total");
    await expect(edgesChoice(page, "Calls")).toBeChecked();

    let answer = nextAnswer(page);
    await edgesChoice(page, "Depends on").click();
    await expect(edgesChoice(page, "Depends on")).toBeChecked();
    await drawnFor(page, await answer);
    expect(reads).toEqual([
      { focus: focusId, mode: "calls" },
      { focus: focusId, mode: "deps" },
    ]);

    await page.reload();
    await expect(layoutChoice(page, "Flow")).toBeChecked();
    await expect(page.getByText(PICK_A_NODE)).toBeVisible();
    answer = nextAnswer(page);
    await searchPick(page, "discounted_total");
    await drawnFor(page, await answer);
    await expect(edgesChoice(page, "Depends on")).toBeChecked();
    expect(reads.at(-1)).toEqual({ focus: focusId, mode: "deps" });

    const count = reads.length;
    answer = nextAnswer(page);
    await edgesChoice(page, "Calls").click();
    await expect(edgesChoice(page, "Calls")).toBeChecked();
    await drawnFor(page, await answer);
    expect(reads.slice(count)).toEqual([{ focus: focusId, mode: "calls" }]);
  });

  test("picking another artifact in Flow drops the selection and the focus", async ({
    page,
    request,
  }) => {
    const repo = makeStandaloneRepo("graph-code-flow");
    try {
      repo.change();
      await ingestStandalone(request, {
        repo: repo.path,
        artifact: OTHER,
        version: `0.1.${Date.now() % 100_000}`,
      });
      const reads = await openGraph(page);
      await flowOf(page, "discounted_total");
      await expect(
        page.getByRole("region", { name: "Node detail" }),
      ).toBeVisible();
      const before = reads.length;
      const row = page.getByTestId(`artifact-row-${OTHER.artifact_id}`);
      if (!(await row.isVisible()))
        await page
          .getByRole("toolbar", { name: "Graph boxes" })
          .getByRole("button", { name: "Artifacts" })
          .click();
      await row.click();
      await expect(page.getByText(PICK_A_NODE)).toBeVisible();
      await expect(drawing(page)).toHaveCount(0);
      await expect(
        page.getByRole("region", { name: "Node detail" }),
      ).toHaveCount(0);
      expect(reads).toHaveLength(before);
    } finally {
      repo.remove();
    }
  });

  test("Flow and its search work while the map's read is still loading", async ({
    page,
  }) => {
    let release = () => {};
    const held = new Promise<void>((resolve) => {
      release = resolve;
    });
    await page.route(backendRoute("/graph_view"), async (route) => {
      if (route.request().method() === "POST") await held;
      await route.fallback();
    });
    try {
      const reads = await openGraph(page);
      const answer = await flowOf(page, "discounted_total");
      expect(reads).toEqual([
        { focus: idOf(answer, "discounted_total"), mode: "calls" },
      ]);
    } finally {
      release();
      await page.unrouteAll({ behavior: "ignoreErrors" });
    }
  });

  test("Flow and its search work after the map's read failed", async ({
    page,
    browserErrors,
  }) => {
    // The failed map read the test makes, as the browser logs it.
    browserErrors.expect(/the server responded with a status of 500/);
    await page.route(backendRoute("/graph_view"), async (route) => {
      if (route.request().method() !== "POST") return route.fallback();
      await route.fulfill({
        status: 500,
        contentType: "application/json",
        headers: { "access-control-allow-origin": "*" },
        body: JSON.stringify({ error: "the map read failed, by the test" }),
      });
    });
    const reads = await openGraph(page);
    await expect(page.getByText("Graph unavailable")).toBeVisible({
      timeout: 30_000,
    });
    const answer = await flowOf(page, "discounted_total");
    expect(reads).toEqual([
      { focus: idOf(answer, "discounted_total"), mode: "calls" },
    ]);
  });

  test("Flow, then Graph, brings the map back", async ({ page }) => {
    await openGraph(page);
    await flowOf(page, "discounted_total");
    await layoutChoice(page, "Graph").click();
    await expect(layoutChoice(page, "Graph")).toBeChecked();
    await expect(drawing(page)).toHaveCount(0);
    await expect(page.getByTestId("graph-canvas-root")).toBeVisible({
      timeout: 60_000,
    });
    await expect(page.getByTestId("cosmos-graph")).toBeVisible();
  });

  test("the layout and the Edges choice work by keyboard alone, at three sizes", async ({
    page,
  }) => {
    const reads = await bridged(page);
    const modes: Record<string, string> = {
      Calls: "calls",
      "Depends on": "deps",
      Contains: "contains",
    };
    for (const size of [
      { width: 1280, height: 800 },
      { width: 768, height: 1024 },
      { width: 375, height: 667 },
    ]) {
      await test.step(`${size.width}x${size.height}`, async () => {
        await page.setViewportSize(size);
        await page.goto(GRAPH_URL);
        const layout = page.getByRole("radiogroup", { name: "Layout" });
        await expect(layoutChoice(page, "Graph")).toBeChecked();
        await tabInto(page, layout);
        await expect.poll(() => focusedIn(layout)).toBe("Graph");
        await page.keyboard.press("ArrowRight");
        await expect.poll(() => focusedIn(layout)).toBe("Flow");
        await page.keyboard.press("Space");
        await expect(layoutChoice(page, "Flow")).toBeChecked();
        await expect(page.getByText(PICK_A_NODE)).toBeVisible();

        const drawn = nextAnswer(page);
        await searchPick(page, "discounted_total");
        await drawnFor(page, await drawn);

        const edges = page.getByRole("radiogroup", { name: "Edges" });
        await tabInto(page, edges);
        const was = await focusedIn(edges);
        await expect(edgesChoice(page, was)).toBeChecked();
        await page.keyboard.press("ArrowRight");
        await expect.poll(() => focusedIn(edges)).not.toBe(was);
        const next = await focusedIn(edges);
        const count = reads.length;
        const answer = nextAnswer(page);
        await page.keyboard.press("Space");
        await expect(edgesChoice(page, next)).toBeChecked();
        await expect(edgesChoice(page, was)).not.toBeChecked();
        await drawnFor(page, await answer);
        expect(reads.slice(count).map((r) => r.mode)).toEqual([modes[next]]);

        await tabInto(page, layout, true);
        await expect.poll(() => focusedIn(layout)).toBe("Flow");
        await page.keyboard.press("ArrowLeft");
        await expect.poll(() => focusedIn(layout)).toBe("Graph");
        await page.keyboard.press("Space");
        await expect(layoutChoice(page, "Graph")).toBeChecked();
        await expect(drawing(page)).toHaveCount(0);
      });
    }
  });

  test("a pointer resting on a box for 300 ms moves, reads and selects nothing", async ({
    page,
  }) => {
    const reads = await openGraph(page);
    await flowOf(page, "discounted_total");
    const before = reads.length;
    const rects = await boxRects(page);
    const target = await box(page, "build").boundingBox();
    expect(target).not.toBeNull();
    if (target === null) return;
    await page.mouse.move(
      target.x + target.width / 2,
      target.y + target.height / 2,
    );
    // The hold the hover rule names: a pointer that rests, not one passing.
    await page.waitForTimeout(300);
    expect(reads).toHaveLength(before);
    await expect(box(page, "discounted_total")).toHaveAttribute(
      "aria-current",
      "true",
    );
    await expect(box(page, "build")).not.toHaveAttribute(
      "aria-current",
      "true",
    );
    expect(await boxRects(page)).toEqual(rects);
  });

  test("the Flow layout has no WCAG A/AA violations", async ({
    page,
  }, testInfo) => {
    await openGraph(page);
    await flowOf(page, "discounted_total");
    const violations = await scan(page, '[data-testid="graph-flow-root"]');
    await testInfo.attach("axe-flow.txt", {
      body: render(violations).join("\n"),
      contentType: "text/plain",
    });
    assertClean(violations, "axe on the Flow layout");
  });
});
