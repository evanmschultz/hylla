import type { Locator, Page, Response } from "@playwright/test";
import { assertClean, render, scan } from "./a11y-scan";
import { BACKEND_ADDR, backendRoute } from "./backend";
import { pressTab } from "./focus-tab";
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
 * three sizes itself. The info box's buttons are left to their own specs.
 */

const SEED = { artifact_id: "hylla-fixture/e2e-seed", branch: "main" };
const GRAPH_URL = `/graph.html?artifact_id=${SEED.artifact_id}&branch=${SEED.branch}`;

/** A second artifact, owned by this file alone, for the scope change. */
const OTHER = { artifact_id: "graph-code-flow-e2e-other", branch: "main" };

const WIDE = "desktop-1280x800";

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
  readonly edges: ReadonlyArray<{ readonly from: string; readonly to: string }>;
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

/**
 * The names on the chain through `name`, sorted: the box, every box above it
 * and every box below it, as the pane draws a pin.
 */
function chainNames(answer: FlowAnswer, name: string): string[] {
  const start = idOf(answer, name);
  const on = new Set([start]);
  for (const [from, to] of [
    ["from", "to"],
    ["to", "from"],
  ] as const) {
    const queue = [start];
    const seen = new Set([start]);
    while (queue.length > 0) {
      const at = queue.pop();
      for (const edge of answer.edges) {
        if (edge[from] !== at || seen.has(edge[to])) continue;
        seen.add(edge[to]);
        on.add(edge[to]);
        queue.push(edge[to]);
      }
    }
  }
  return answer.nodes
    .filter((n) => on.has(n.id))
    .map((n) => n.name)
    .sort();
}

/** The strip above the drawing that names the pinned box. */
const pinStrip = (page: Page): Locator =>
  page.getByTestId("graph-flow-root").locator("[data-flow-pinned]");

/** Waits until `name` is pinned: the strip names it and its chain is drawn. */
async function pinnedTo(
  page: Page,
  answer: FlowAnswer,
  name: string,
): Promise<void> {
  await expect(pinStrip(page)).toHaveText(
    new RegExp(`Pinned: ${escaped(name)}`),
  );
  await expect(box(page, name)).toHaveAttribute("data-pinned", "");
  await expect
    .poll(() => drawnNames(page), { timeout: 30_000 })
    .toEqual(chainNames(answer, name));
}

/** Waits until no box is pinned and the whole answer is drawn again. */
async function unpinned(page: Page, answer: FlowAnswer): Promise<void> {
  await expect(pinStrip(page)).toHaveCount(0);
  await expect(drawing(page).locator("[data-pinned]")).toHaveCount(0);
  await drawnFor(page, answer);
}

/** Pins `name` by two clicks: the first selects it, the second pins it. */
async function pinByClicks(
  page: Page,
  answer: FlowAnswer,
  name: string,
): Promise<void> {
  await box(page, name).click();
  await expect(box(page, name)).toHaveAttribute("aria-current", "true");
  await box(page, name).click();
  await pinnedTo(page, answer, name);
}

/**
 * Starts recording how the drawing moves: every CSS transition or animation
 * that starts in the drawing or the pin strip, and each distinct place the
 * box named `name` takes, frame by frame. The reader stops the recording.
 */
async function recordMotion(
  page: Page,
  name: string,
): Promise<() => Promise<{ started: string[]; places: number }>> {
  await page.evaluate((watched) => {
    const w = window as unknown as {
      __e2eMotion: { started: string[]; places: Set<string>; frame: number };
    };
    const moving = (target: EventTarget | null) =>
      target instanceof Element &&
      target.closest(".flow-surface, [data-flow-pinned]") !== null;
    const motion = {
      started: [] as string[],
      places: new Set<string>(),
      frame: 0,
    };
    w.__e2eMotion = motion;
    const note = (e: Event) => {
      if (moving(e.target))
        motion.started.push(`${e.type} on ${(e.target as Element).className}`);
    };
    document.addEventListener("transitionrun", note, true);
    document.addEventListener("animationstart", note, true);
    const place = () => {
      const el = [...document.querySelectorAll("[data-flow-node]")].find(
        (b) => (b.getAttribute("aria-label") ?? "").split(", ")[0] === watched,
      );
      if (el !== undefined) {
        const r = el.getBoundingClientRect();
        motion.places.add([r.x, r.y, r.width, r.height].join(","));
      }
      motion.frame = requestAnimationFrame(place);
    };
    place();
  }, name);
  return () =>
    page.evaluate(() => {
      const motion = (
        window as unknown as {
          __e2eMotion: {
            started: string[];
            places: Set<string>;
            frame: number;
          };
        }
      ).__e2eMotion;
      cancelAnimationFrame(motion.frame);
      const running = document
        .getAnimations()
        .filter((a) => {
          const target = (a.effect as KeyframeEffect | null)?.target;
          return (
            target instanceof Element &&
            target.closest(".flow-surface, [data-flow-pinned]") !== null
          );
        })
        .map((a) => `running ${a.constructor.name}`);
      return {
        started: [...motion.started, ...running],
        places: motion.places.size,
      };
    });
}

/** Waits until the boxes hold still over two frames. */
async function boxesStill(page: Page): Promise<void> {
  const twoFrames = () =>
    page.evaluate(
      () =>
        new Promise<void>((resolve) =>
          requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
        ),
    );
  await expect
    .poll(async () => {
      const before = await boxRects(page);
      await twoFrames();
      return JSON.stringify(before) === JSON.stringify(await boxRects(page));
    })
    .toBe(true);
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

/** The drawing's place and scale on screen, as its world element holds them. */
async function worldTransform(page: Page): Promise<string> {
  return drawing(page)
    .locator(".flow-world")
    .evaluate((el) => (el as HTMLElement).style.transform);
}

/** Closes the node info box, which takes the selection with it. */
async function closeInfoBox(page: Page): Promise<void> {
  await page
    .getByRole("region", { name: "Node detail" })
    .getByRole("button", { name: "Close node detail" })
    .click();
  await expect(page.getByTestId("graph-flow-frame")).toHaveAttribute(
    "data-detail-room",
    "none",
  );
}

/** An element's screen rect; it must be on the page. */
async function rectOf(target: Locator): Promise<{
  x: number;
  y: number;
  width: number;
  height: number;
}> {
  const r = await target.boundingBox();
  if (r === null) throw new Error("not on the page");
  return r;
}

/** The drawing's visible part: the view that clips its boxes. */
const viewRect = (page: Page) => rectOf(drawing(page).locator(".flow-view"));

/** The names of the lit boxes, sorted. */
async function litNames(page: Page): Promise<string[]> {
  return drawing(page)
    .locator("[data-flow-node][data-lit]")
    .evaluateAll((els) =>
      els
        .map((el) => (el.getAttribute("aria-label") ?? "").split(", ")[0])
        .sort(),
    );
}

/** Tabs until focus is inside `group`; bounded. */
async function tabInto(
  page: Page,
  group: Locator,
  back = false,
): Promise<void> {
  for (let i = 0; i < 80; i += 1) {
    await pressTab(page, back);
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

/**
 * From the moment `fail()` is called, every flow layout the page posts to its
 * layout worker fails at once with an error of the case's own, as a worker
 * that could not lay the graph out answers; layouts posted before then run
 * on the real worker.
 */
async function failLaterLayouts(page: Page): Promise<() => Promise<void>> {
  await page.addInitScript(() => {
    const Real = window.Worker;
    const w = window as unknown as { __e2eFailLayouts: boolean };
    w.__e2eFailLayouts = false;
    window.Worker = class extends Real {
      postMessage(message: unknown, transfer?: unknown): void {
        const asked = message as { id?: unknown; graph?: unknown } | null;
        if (
          w.__e2eFailLayouts &&
          typeof asked?.id === "number" &&
          asked.graph !== undefined
        ) {
          const id = asked.id;
          setTimeout(() =>
            this.onmessage?.(
              new MessageEvent("message", {
                data: { id, ok: false, message: "e2e: the layout fails" },
              }),
            ),
          );
          return;
        }
        super.postMessage(message, transfer as Transferable[]);
      }
    };
  });
  return () =>
    page.evaluate(() => {
      (window as unknown as { __e2eFailLayouts: boolean }).__e2eFailLayouts =
        true;
    });
}

/**
 * Starts recording each text the map's summary line shows, in order, from
 * the first time it is on the page; the reader returns them.
 */
async function recordSummaries(page: Page): Promise<() => Promise<string[]>> {
  await page.evaluate(() => {
    const w = window as unknown as { __e2eSummaries: string[] };
    w.__e2eSummaries = [];
    const note = () => {
      const text = document.querySelector(
        '[data-testid="graph-data-summary"]',
      )?.textContent;
      if (text == null || w.__e2eSummaries.at(-1) === text) return;
      w.__e2eSummaries.push(text);
    };
    note();
    new MutationObserver(note).observe(document.body, {
      childList: true,
      subtree: true,
      characterData: true,
    });
  });
  return () =>
    page.evaluate(
      () => (window as unknown as { __e2eSummaries: string[] }).__e2eSummaries,
    );
}

/**
 * The left edges of the drawn boxes' columns, on screen, each once and
 * sorted: the flow runs left to right, so a column is one left edge.
 */
async function columnLefts(page: Page): Promise<number[]> {
  const lefts = Object.values(await boxRects(page)).map(([x]) => Math.round(x));
  return [...new Set(lefts)].sort((p, q) => p - q);
}

/** How many columns of the answer the named boxes stand in. */
const columnsOf = (answer: FlowAnswer, names: readonly string[]): number =>
  new Set(
    answer.nodes.filter((n) => names.includes(n.name)).map((n) => n.column),
  ).size;

/** Waits until the drawing's columns stand one step apart, with no band left empty. */
async function noEmptyBand(page: Page, columns: number): Promise<void> {
  await boxesStill(page);
  const lefts = await columnLefts(page);
  expect(lefts).toHaveLength(columns);
  const steps = lefts.slice(1).map((x, i) => x - lefts[i]);
  for (const step of steps)
    expect(Math.abs(step - steps[0])).toBeLessThanOrEqual(2);
}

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
    const reads = await openGraph(page);
    await flowOf(page, "discounted_total");
    // The info box has a room of its own beside the drawing, not over it.
    await expect(page.getByTestId("graph-flow-frame")).toHaveAttribute(
      "data-detail-room",
      "side",
    );
    const info = await page
      .getByRole("region", { name: "Node detail" })
      .boundingBox();
    const drawn = await drawing(page).boundingBox();
    expect(info).not.toBeNull();
    expect(drawn).not.toBeNull();
    if (info !== null && drawn !== null)
      expect(drawn.x + drawn.width).toBeLessThanOrEqual(info.x + 1);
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
    // The map's read is held for the whole case: building the map's renderer
    // and its layout takes the page's main thread for seconds in a headless
    // browser on a loaded machine, and a key press or a read of the focus
    // then waits on the map, not on the choice this case is about.
    let release = () => {};
    const held = new Promise<void>((resolve) => {
      release = resolve;
    });
    await page.route(backendRoute("/graph_view"), async (route) => {
      if (route.request().method() === "POST") await held;
      await route.fallback();
    });
    const modes: Record<string, string> = {
      Calls: "calls",
      "Depends on": "deps",
      Contains: "contains",
    };
    try {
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
    } finally {
      release();
      await page.unrouteAll({ behavior: "ignoreErrors" });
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

  test("a box clicked where the info box's room opens is brought whole into view, by one jump", async ({
    page,
  }) => {
    const reads = await openGraph(page);
    await flowOf(page, "discounted_total");
    const frame = page.getByTestId("graph-flow-frame");
    await closeInfoBox(page);
    await boxesStill(page);
    const before = reads.length;
    // `apply` drawn whole in the right 320 px of the drawing, where the
    // room opens.
    const view = await viewRect(page);
    const was = await rectOf(box(page, "apply"));
    const right = view.x + view.width - 24;
    await page.mouse.move(view.x + 8, view.y + 8);
    await page.mouse.wheel(was.x + was.width - right, 0);
    await expect
      .poll(async () => {
        const r = await rectOf(box(page, "apply"));
        return Math.round(r.x + r.width - right);
      })
      .toBe(0);
    await boxesStill(page);
    const under = await rectOf(box(page, "apply"));
    expect(under.x).toBeGreaterThanOrEqual(view.x);
    expect(under.x + under.width).toBeGreaterThan(view.x + view.width - 320);

    const motion = await recordMotion(page, "apply");
    await box(page, "apply").click();
    await expect(box(page, "apply")).toHaveAttribute("aria-current", "true");
    await expect(frame).toHaveAttribute("data-detail-room", "side");
    await boxesStill(page);
    const { started, places } = await motion();
    expect(started).toEqual([]);
    // Where it stood, then where one jump put it.
    expect(places).toBeLessThanOrEqual(2);
    const shown = await rectOf(box(page, "apply"));
    const drawn = await viewRect(page);
    const info = await rectOf(
      page.getByRole("region", { name: "Node detail" }),
    );
    expect(drawn.width).toBeLessThan(view.width);
    expect(shown.x).toBeGreaterThanOrEqual(drawn.x);
    expect(shown.y).toBeGreaterThanOrEqual(drawn.y);
    expect(shown.x + shown.width).toBeLessThanOrEqual(drawn.x + drawn.width);
    expect(shown.y + shown.height).toBeLessThanOrEqual(drawn.y + drawn.height);
    expect(shown.x + shown.width).toBeLessThanOrEqual(info.x);
    expect(reads).toHaveLength(before);
  });

  test("a box picked from search where the info box's room opens stays put until its own drawing comes", async ({
    page,
  }) => {
    await openGraph(page);
    await flowOf(page, "discounted_total");
    const frame = page.getByTestId("graph-flow-frame");
    await closeInfoBox(page);
    await boxesStill(page);
    // `apply` drawn whole in the right 320 px of the drawing, where the
    // room opens.
    const view = await viewRect(page);
    const was = await rectOf(box(page, "apply"));
    const right = view.x + view.width - 24;
    await page.mouse.move(view.x + 8, view.y + 8);
    await page.mouse.wheel(was.x + was.width - right, 0);
    await expect
      .poll(async () => {
        const r = await rectOf(box(page, "apply"));
        return Math.round(r.x + r.width - right);
      })
      .toBe(0);
    await boxesStill(page);
    const under = await rectOf(box(page, "apply"));
    expect(under.x + under.width).toBeGreaterThan(view.x + view.width - 320);
    /** Where `apply` stands in the drawing's view, which a strip may push. */
    const inView = async () => {
      const r = await rectOf(box(page, "apply"));
      const v = await viewRect(page);
      return { x: r.x - v.x, y: r.y - v.y, width: r.width, height: r.height };
    };
    const placed = await inView();

    // The pick is a new focus: the drawing it replaces does not move while
    // the read is out.
    const held = await holdFlowReads(page);
    const answer = nextAnswer(page);
    await searchPick(page, "apply");
    await expect(frame).toHaveAttribute("data-detail-room", "side");
    await boxesStill(page);
    expect(await inView()).toEqual(placed);
    held.release();
    await drawnFor(page, await answer);
    await boxesStill(page);
    const shown = await rectOf(box(page, "apply"));
    const drawn = await viewRect(page);
    expect(shown.x).toBeGreaterThanOrEqual(drawn.x);
    expect(shown.x + shown.width).toBeLessThanOrEqual(drawn.x + drawn.width);
  });

  test("a pointer resting on a box with nothing selected shows its hover box and lights its chain, and moves and reads nothing", async ({
    page,
  }) => {
    const reads = await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    await closeInfoBox(page);
    await boxesStill(page);
    const before = reads.length;
    const rects = await boxRects(page);
    await expect(drawing(page).locator('[aria-current="true"]')).toHaveCount(0);
    await box(page, "build").hover();
    const hover = page.getByRole("tooltip");
    await expect(hover).toBeVisible();
    await expect(hover.locator(".flow-hover-title")).toHaveText("build");
    await expect
      .poll(() => litNames(page))
      .toEqual(chainNames(answer, "build"));
    // Its chain's links light too.
    expect(
      await drawing(page).locator("path[data-lit]").count(),
    ).toBeGreaterThan(0);
    await expect(drawing(page).locator('[aria-current="true"]')).toHaveCount(0);
    expect(await boxRects(page)).toEqual(rects);
    expect(reads).toHaveLength(before);
  });

  test("a press on a hovered box keeps its chain lit while the button is down, and the click picks it", async ({
    page,
  }) => {
    const reads = await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    await closeInfoBox(page);
    await boxesStill(page);
    const before = reads.length;
    const rects = await boxRects(page);
    await box(page, "build").hover();
    await expect(page.getByRole("tooltip")).toBeVisible();
    const chain = chainNames(answer, "build");
    await expect.poll(() => litNames(page)).toEqual(chain);
    await page.mouse.down();
    await expect(page.getByRole("tooltip")).toHaveCount(0);
    // Two frames painted with the button down: the chain stayed lit in each.
    for (let frame = 0; frame < 2; frame += 1) {
      await page.evaluate(
        () => new Promise((done) => requestAnimationFrame(() => done(null))),
      );
      expect(await litNames(page)).toEqual(chain);
    }
    expect(await boxRects(page)).toEqual(rects);
    expect(reads).toHaveLength(before);
    await page.mouse.up();
    await expect(box(page, "build")).toHaveAttribute("aria-current", "true");
  });

  test("a pointer that leaves the box takes its hover box and its lit chain away", async ({
    page,
  }) => {
    const reads = await openGraph(page);
    await flowOf(page, "discounted_total");
    await closeInfoBox(page);
    await boxesStill(page);
    const before = reads.length;
    const rects = await boxRects(page);
    await box(page, "build").hover();
    await expect(page.getByRole("tooltip")).toBeVisible();
    await page.getByTestId("flow-status").hover();
    await expect(page.getByRole("tooltip")).toHaveCount(0);
    await expect.poll(() => litNames(page)).toEqual([]);
    await expect(drawing(page).locator('[aria-current="true"]')).toHaveCount(0);
    expect(await boxRects(page)).toEqual(rects);
    expect(reads).toHaveLength(before);
  });

  test("Esc takes the hover box and its lit chain away, and nothing moves, the view's place and scale too", async ({
    page,
  }) => {
    const reads = await openGraph(page);
    await flowOf(page, "discounted_total");
    await closeInfoBox(page);
    await boxesStill(page);
    const before = reads.length;
    const rects = await boxRects(page);
    const world = await worldTransform(page);
    await box(page, "build").hover();
    const hover = page.getByRole("tooltip");
    await expect(hover).toBeVisible();
    expect(await boxRects(page)).toEqual(rects);
    expect(await worldTransform(page)).toBe(world);
    // The keys are not on the drawing: Esc still closes the box, and only it.
    await page.keyboard.press("Escape");
    await expect(hover).toHaveCount(0);
    await expect.poll(() => litNames(page)).toEqual([]);
    await expect(drawing(page).locator('[aria-current="true"]')).toHaveCount(0);
    expect(await boxRects(page)).toEqual(rects);
    expect(await worldTransform(page)).toBe(world);
    expect(reads).toHaveLength(before);
  });

  test.describe("under a finger", () => {
    test.use({ hasTouch: true });

    test("a tap on a box shows no hover box; it selects as it always has", async ({
      page,
    }) => {
      await openGraph(page);
      await flowOf(page, "discounted_total");
      await closeInfoBox(page);
      await boxesStill(page);
      await box(page, "build").tap();
      await expect(box(page, "build")).toHaveAttribute("aria-current", "true");
      // Past the rest a pointer would take: a finger never shows the box.
      await page.waitForTimeout(300);
      await expect(page.getByRole("tooltip")).toHaveCount(0);
    });
  });

  test("a second click on the selected box pins it: the strip names it and only its chain is drawn", async ({
    page,
  }) => {
    const reads = await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    const whole = await drawnNames(page);
    const chain = chainNames(answer, "apply");
    // The fixture's chain through `apply` leaves a box out.
    expect(chain.length).toBeLessThan(whole.length);
    const before = reads.length;

    await box(page, "apply").click();
    await expect(box(page, "apply")).toHaveAttribute("aria-current", "true");
    await expect(pinStrip(page)).toHaveCount(0);
    await box(page, "apply").click();
    await pinnedTo(page, answer, "apply");
    await expect(
      pinStrip(page).getByRole("button", { name: "Show pinned box apply" }),
    ).toBeVisible();
    await expect(
      pinStrip(page).getByRole("button", { name: "Unpin apply" }),
    ).toBeVisible();
    await expect(box(page, "apply")).toHaveAttribute("aria-current", "true");
    expect(await drawing(page).locator("[data-flow-node]").count()).toBe(
      chain.length,
    );
    // The pin cuts the drawing it has: no new read.
    expect(reads).toHaveLength(before);
  });

  test("Unpin and Esc each bring the whole drawing back", async ({ page }) => {
    const reads = await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    const before = reads.length;

    await pinByClicks(page, answer, "apply");
    await pinStrip(page).getByRole("button", { name: "Unpin apply" }).click();
    await unpinned(page, answer);
    // Unpin keeps the selection.
    await expect(box(page, "apply")).toHaveAttribute("aria-current", "true");

    // The selected box pins again on one more click; Esc unpins it.
    await box(page, "apply").click();
    await pinnedTo(page, answer, "apply");
    await expect(box(page, "apply")).toBeFocused();
    await page.keyboard.press("Escape");
    await unpinned(page, answer);
    await expect(box(page, "apply")).toHaveAttribute("aria-current", "true");
    expect(reads).toHaveLength(before);
  });

  test("a click and a second click on another box of the pinned chain move the pin to it", async ({
    page,
  }) => {
    const reads = await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    expect(chainNames(answer, "apply")).toContain("build");
    const before = reads.length;

    await pinByClicks(page, answer, "apply");
    // One click selects: the pin stays.
    await box(page, "build").click();
    await expect(box(page, "build")).toHaveAttribute("aria-current", "true");
    await expect(pinStrip(page)).toHaveText(/Pinned: apply/);
    expect(await drawnNames(page)).toEqual(chainNames(answer, "apply"));
    // The second click pins it, and its own chain is drawn.
    await box(page, "build").click();
    await pinnedTo(page, answer, "build");
    await expect(drawing(page).locator("[data-pinned]")).toHaveCount(1);
    expect(reads).toHaveLength(before);
  });

  test("the status line says how many boxes the pin hides", async ({
    page,
  }) => {
    await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    const whole = await drawnNames(page);
    const hidden = whole.length - chainNames(answer, "apply").length;
    expect(hidden).toBeGreaterThan(0);

    await pinByClicks(page, answer, "apply");
    await expect(
      page.getByTestId("graph-flow-root").getByTestId("flow-status"),
    ).toContainText(
      hidden === 1
        ? "1 node is outside the pinned chain and hidden."
        : `${hidden} nodes are outside the pinned chain and hidden.`,
    );
  });

  test("Show pinned box brings the pinned box back from off screen and gives it the keys", async ({
    page,
  }) => {
    const reads = await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    const before = reads.length;
    await pinByClicks(page, answer, "apply");
    await boxesStill(page);

    // Shift and an arrow pan the drawing until the box is out of view.
    const outOfView = async () => {
      const view = await viewRect(page);
      const r = await rectOf(box(page, "apply"));
      return r.x + r.width <= view.x || r.x >= view.x + view.width;
    };
    await drawing(page).focus();
    for (let i = 0; i < 80 && !(await outOfView()); i += 1)
      await page.keyboard.press("Shift+ArrowLeft");
    expect(await outOfView()).toBe(true);

    await pinStrip(page)
      .getByRole("button", { name: "Show pinned box apply" })
      .click();
    await expect(box(page, "apply")).toBeFocused();
    await boxesStill(page);
    const view = await viewRect(page);
    const shown = await rectOf(box(page, "apply"));
    expect(shown.x).toBeGreaterThanOrEqual(view.x);
    expect(shown.y).toBeGreaterThanOrEqual(view.y);
    expect(shown.x + shown.width).toBeLessThanOrEqual(view.x + view.width);
    expect(shown.y + shown.height).toBeLessThanOrEqual(view.y + view.height);
    expect(reads).toHaveLength(before);
  });

  test("P pins the box that has the keys, and P again unpins it", async ({
    page,
  }) => {
    const reads = await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    const before = reads.length;
    await box(page, "apply").click();
    await expect(box(page, "apply")).toBeFocused();

    await page.keyboard.press("p");
    await pinnedTo(page, answer, "apply");
    await expect(box(page, "apply")).toBeFocused();

    await page.keyboard.press("p");
    await unpinned(page, answer);
    await expect(box(page, "apply")).toHaveAttribute("aria-current", "true");
    expect(reads).toHaveLength(before);
  });

  test("a pin and an unpin move nothing by animation", async ({ page }) => {
    await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    await box(page, "apply").click();
    await expect(box(page, "apply")).toBeFocused();
    await boxesStill(page);

    for (const [step, key, settled] of [
      ["pin", "p", () => pinnedTo(page, answer, "apply")],
      ["unpin", "Escape", () => unpinned(page, answer)],
    ] as const) {
      await test.step(step, async () => {
        const motion = await recordMotion(page, "apply");
        await page.keyboard.press(key);
        await settled();
        await boxesStill(page);
        const { started, places } = await motion();
        expect(started).toEqual([]);
        // A jump moves the box once for each change: the new drawing, the
        // strip's room and the box brought into view. A tween moves it on
        // many frames.
        expect(places).toBeLessThanOrEqual(4);
      });
    }
  });

  test("on a narrow drawing, Tab goes from the selected box to the strip's Open source, and Enter asks for that box's source", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 375, height: 667 });
    await openGraph(page);
    // The standalone route mounts no editor, so it offers no source: the
    // case gives it one, from the page's own module.
    await page.evaluate(async () => {
      const opener = (await import(
        "/src/modules/editor/lib/sourceOpener.ts" as string
      )) as {
        setSourceOpener(
          open: (path: string, from: number, to: number) => void,
        ): void;
      };
      opener.setSourceOpener(() => {});
    });
    const answer = await flowOf(page, "discounted_total");
    await box(page, "build").click();
    await expect(box(page, "build")).toHaveAttribute("aria-current", "true");
    await expect(box(page, "build")).toBeFocused();
    const strip = drawing(page).locator(".flow-strip-row");
    await expect(strip.locator(".flow-strip")).toHaveText("Selected: build");
    const button = strip.getByRole("button", {
      name: "Open source",
      exact: true,
    });
    await expect(button).toBeVisible();
    const size = await rectOf(button);
    expect(size.width).toBeGreaterThanOrEqual(44);
    expect(size.height).toBeGreaterThanOrEqual(44);
    // Past the boxes after the selected one on the page, the strip's name
    // takes no focus: the button is the next stop.
    await tabInto(page, strip);
    await expect(button).toBeFocused();
    const asked = page.waitForRequest(
      (r) =>
        r.method() === "POST" && new URL(r.url()).pathname === "/node_source",
      { timeout: 30_000 },
    );
    await page.keyboard.press("Enter");
    const body = (await asked).postDataJSON() as { id: string };
    expect(body.id).toBe(idOf(answer, "build"));
  });

  test("P, then Esc, unpin and keep the keys on the box", async ({ page }) => {
    const reads = await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    const before = reads.length;
    await box(page, "apply").click();
    await expect(box(page, "apply")).toBeFocused();

    await page.keyboard.press("p");
    await pinnedTo(page, answer, "apply");
    await expect(box(page, "apply")).toBeFocused();
    await page.keyboard.press("Escape");
    await unpinned(page, answer);
    await expect(box(page, "apply")).toBeFocused();
    await expect(box(page, "apply")).toHaveAttribute("aria-current", "true");
    expect(reads).toHaveLength(before);
  });

  test("Unpin from the keyboard gives the box the keys", async ({ page }) => {
    const reads = await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    const before = reads.length;
    await box(page, "apply").click();
    await expect(box(page, "apply")).toBeFocused();
    await page.keyboard.press("p");
    await pinnedTo(page, answer, "apply");
    await expect(box(page, "apply")).toBeFocused();

    // The strip stands before the drawing: Shift and Tab reach its last
    // button, Unpin, first.
    const unpin = pinStrip(page).getByRole("button", { name: "Unpin apply" });
    await tabInto(page, pinStrip(page), true);
    await expect(unpin).toBeFocused();
    await page.keyboard.press("Enter");
    await unpinned(page, answer);
    await expect(box(page, "apply")).toBeFocused();
    expect(reads).toHaveLength(before);
  });

  test("with a pin, a search that matches nothing and then one that matches keep the keys in the search box", async ({
    page,
  }) => {
    const reads = await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    await pinByClicks(page, answer, "apply");
    await boxesStill(page);
    const before = reads.length;

    const query = page.getByLabel("Search query");
    await query.click();
    await expect(query).toBeFocused();
    // Made at run time, so the fixture's sources never hold the word.
    await query.fill(["zz9qx", "flow", "never", "token"].join(""));
    await expect(page.getByTestId("search-empty")).toBeVisible({
      timeout: 30_000,
    });
    await expect(query).toBeFocused();
    await query.fill("build");
    await expect(page.getByTestId("search-hit").first()).toBeVisible({
      timeout: 30_000,
    });
    await expect(query).toBeFocused();
    await boxesStill(page);
    await expect(query).toBeFocused();
    await expect(pinStrip(page)).toHaveText(/Pinned: apply/);
    expect(reads).toHaveLength(before);
  });

  test("the pin strip stays put while the drawing pans and zooms", async ({
    page,
  }) => {
    await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    await pinByClicks(page, answer, "apply");
    await boxesStill(page);
    const strip = await rectOf(pinStrip(page));
    const view = await viewRect(page);
    await page.mouse.move(view.x + view.width / 2, view.y + view.height / 2);

    for (const [step, move] of [
      ["pan", () => page.mouse.wheel(120, 80)],
      [
        "zoom",
        async () => {
          await page.keyboard.down("Control");
          await page.mouse.wheel(0, -240);
          await page.keyboard.up("Control");
        },
      ],
    ] as const) {
      await test.step(step, async () => {
        const world = await worldTransform(page);
        await move();
        await expect.poll(() => worldTransform(page)).not.toBe(world);
        await boxesStill(page);
        expect(await rectOf(pinStrip(page))).toEqual(strip);
        await expect(pinStrip(page)).toHaveText(/Pinned: apply/);
      });
    }
  });

  test("when the pinned chain cannot be laid out, the whole drawing stays with the rest dimmed, and a click off the chain drops the pin", async ({
    page,
  }) => {
    const failLayouts = await failLaterLayouts(page);
    const reads = await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    const chain = chainNames(answer, "apply");
    const off = (await drawnNames(page)).filter((n) => !chain.includes(n));
    expect(off.length).toBeGreaterThan(0);
    const before = reads.length;

    await failLayouts();
    await box(page, "apply").click();
    await expect(box(page, "apply")).toHaveAttribute("aria-current", "true");
    await box(page, "apply").click();
    await expect(pinStrip(page)).toHaveText(/Pinned: apply/);
    await expect(
      page.getByTestId("graph-flow-root").getByTestId("flow-status"),
    ).toContainText("Could not lay out the nodes");
    // The whole graph stays drawn: the boxes off the chain are dimmed.
    await drawnFor(page, answer);
    for (const name of off)
      await expect(box(page, name)).toHaveAttribute("data-dim", "");
    for (const name of chain)
      await expect(box(page, name)).not.toHaveAttribute("data-dim", "");

    await box(page, off[0]).click();
    await expect(box(page, off[0])).toHaveAttribute("aria-current", "true");
    await unpinned(page, answer);
    expect(reads).toHaveLength(before);
  });

  test("on a phone-wide pane the pin strip's buttons are 44 px", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 375, height: 667 });
    await openGraph(page);
    await flowOf(page, "discounted_total");
    // The focus box is selected by the pick: one more click pins it.
    await box(page, "discounted_total").click();
    await expect(pinStrip(page)).toHaveText(/Pinned: discounted_total/);
    for (const name of [
      "Show pinned box discounted_total",
      "Unpin discounted_total",
    ]) {
      const size = await rectOf(pinStrip(page).getByRole("button", { name }));
      expect(size.width, name).toBeGreaterThanOrEqual(44);
      expect(size.height, name).toBeGreaterThanOrEqual(44);
    }
  });

  test("the real layout worker leaves no column empty, in the whole flow and in a pinned chain", async ({
    page,
  }) => {
    await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    await closeInfoBox(page);
    await noEmptyBand(
      page,
      columnsOf(
        answer,
        answer.nodes.map((n) => n.name),
      ),
    );
    await pinByClicks(page, answer, "apply");
    await noEmptyBand(page, columnsOf(answer, chainNames(answer, "apply")));
  });

  test("Flow, then Graph: the map's summary says the renderer is missing until the new canvas is drawn", async ({
    page,
  }) => {
    await openGraph(page);
    const summary = page.getByTestId("graph-data-summary");
    await expect(summary).toBeAttached({ timeout: 60_000 });
    await expect(page.getByTestId("cosmos-graph")).toBeVisible({
      timeout: 60_000,
    });
    await expect(summary).not.toContainText("renderer: missing", {
      timeout: 60_000,
    });

    await flowOf(page, "discounted_total");
    await expect(summary).toHaveCount(0);
    const shown = await recordSummaries(page);
    await layoutChoice(page, "Graph").click();
    await expect(page.getByTestId("cosmos-graph")).toBeVisible({
      timeout: 60_000,
    });
    await expect(summary).not.toContainText("renderer: missing", {
      timeout: 60_000,
    });
    const texts = await shown();
    expect(texts.length).toBeGreaterThan(1);
    expect(texts[0]).toContain("renderer: missing");
  });

  test("the Flow layout with the pin strip open has no WCAG A/AA violations", async ({
    page,
  }, testInfo) => {
    await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    await pinByClicks(page, answer, "apply");
    const violations = await scan(page, '[data-testid="graph-flow-root"]');
    await testInfo.attach("axe-flow-pinned.txt", {
      body: render(violations).join("\n"),
      contentType: "text/plain",
    });
    assertClean(violations, "axe on the Flow layout with a pin");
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

test.describe("the Flow layout in WebKit", () => {
  test.describe.configure({ timeout: 120_000 });

  test.beforeEach(({ page: _page }, testInfo) => {
    test.skip(
      !testInfo.project.name.startsWith("webkit-"),
      "a click gives a button no focus only in WebKit",
    );
  });

  // A press on a box in WebKit gives the drawing's region the keys, and the
  // pin then hands them to the pinned box.
  test.fixme(
    true,
    "turn back on and fix once the feature is built; card d228f48d-e26d-43f5-97c4-fe0f69f571a8",
  );

  test("a pin by the mouse gives the pinned box no keys", async ({ page }) => {
    const reads = await openGraph(page);
    const answer = await flowOf(page, "discounted_total");
    const before = reads.length;
    await page.evaluate(() => {
      (window as unknown as { __e2eKeysAt: Element | null }).__e2eKeysAt =
        document.activeElement;
    });
    const keysStay = () =>
      page.evaluate(
        () =>
          document.activeElement ===
          (window as unknown as { __e2eKeysAt: Element | null }).__e2eKeysAt,
      );

    await pinByClicks(page, answer, "apply");
    await boxesStill(page);
    await expect(box(page, "apply")).not.toBeFocused();
    await expect(
      page.getByTestId("graph-flow-root").locator(":focus"),
    ).toHaveCount(0);
    expect(await keysStay()).toBe(true);
    expect(reads).toHaveLength(before);
  });
});
