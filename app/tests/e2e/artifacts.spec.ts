import { graphLayoutFor } from "../../src/features/graph/graphLayout";
import { BACKEND_ADDR, backendRoute } from "./backend";
import { collectBrowserErrors } from "./console-collectors";
import {
  type APIRequestContext,
  expect,
  type Locator,
  type Page,
  test,
} from "./protocol-capture";
import {
  ingestStandalone,
  makeStandaloneRepo,
  type StandaloneRepo,
} from "./standalone-repo";

/**
 * FE3 — artifact pane, vs the LIVE devserver (never a fixture/binding-less
 * build). Exercises `useArtifacts` + `ArtifactPane` through the
 * real `/graph.html` window against http://127.0.0.1:4952.
 *
 * CORS NOTE: the devserver ships a native permissive dev-CORS layer, so the
 * passthrough below exists for the fault-injection route (`**\/artifacts`
 * abort) to share one interception surface, not to reach the backend.
 *
 * Acceptance:
 *  (1) the seeded fixture AND this spec's own provisioned artifact both list;
 *      switching scope re-renders the graph with a different `node_total`;
 *  (2) coverage `0` renders `0%` honestly (never `NaN`);
 *  (3) an artifact-list failure surfaces `[role="alert"]`/`[data-tone="error"]`;
 *  (4) 3 viewports, 0 console errors.
 */

const BACKEND = BACKEND_ADDR;
const GRAPH_URL = "/graph.html";

/**
 * The SECOND artifact this spec needs, provisioned by the spec itself: the
 * harness seeds exactly ONE artifact, so a run that borrowed a sibling spec's
 * ingest passed or failed on scheduling order under `fullyParallel`. Owned
 * here and read by no other spec — the id is a literal so that claim is
 * greppable.
 */
const SCOPE_ARTIFACT = { artifact_id: "artifacts-e2e-scope", branch: "main" };

/**
 * One tiny file against the seeded fixture's four, so the provisioned artifact
 * can never win `useGraphData`'s largest-`node_count` default pick and become
 * the default scope for specs that pass no override.
 *
 * Synthesised rather than an in-repo crate: see `standalone-repo.ts` for why no
 * workspace member can be an ingest root.
 */
let scopeRepo: StandaloneRepo;

test.beforeAll(() => {
  scopeRepo = makeStandaloneRepo("artifacts-scope");
});
test.afterAll(() => scopeRepo?.remove());

/**
 * A release identity unique per millisecond. The semver number is decimal
 * (minor below 10^6, patch below 10^9), so the millisecond splits across minor
 * and patch with base 2^21 and both stay inside those limits; a
 * version that recurs re-maps an existing snapshot and the ingest is refused
 * as a mapping conflict.
 */
function uniqueVersion(): string {
  const field = 2 ** 21;
  const ms = Date.now();
  return `0.${Math.floor(ms / field) % field}.${ms % field}`;
}

/**
 * Changes the scope repo and ingests it into {@link SCOPE_ARTIFACT};
 * returns nodes_written. Another project or a retry ingests into the same
 * artifact, and an unchanged tree's rows would all be kept.
 */
async function provisionScopeArtifact(
  request: APIRequestContext,
): Promise<number> {
  scopeRepo.change();
  const report = await ingestStandalone(request, {
    repo: scopeRepo.path,
    artifact: SCOPE_ARTIFACT,
    version: uniqueVersion(),
  });
  return report.nodes_written;
}

/** Installs a CORS passthrough for the devserver — real request, +ACAO header. */
async function allowCors(page: Page): Promise<void> {
  await page.route(backendRoute(), async (route) => {
    const cors = {
      "access-control-allow-origin": "*",
      "access-control-allow-methods": "GET,POST,OPTIONS",
      "access-control-allow-headers": "content-type",
    };
    if (route.request().method() === "OPTIONS") {
      await route.fulfill({ status: 204, headers: cors });
      return;
    }
    const res = await route.fetch();
    await route.fulfill({
      response: res,
      headers: { ...res.headers(), ...cors },
    });
  });
}

const ROW_TESTID_PREFIX = "artifact-row-";

/**
 * `artifact_id`s the live corpus tracks. Deduped on id alone because a row's
 * testid carries no branch, so a per-branch expectation could never be
 * discharged against the DOM.
 */
async function trackedArtifactIds(
  request: APIRequestContext,
): Promise<string[]> {
  const res = await request.get(`http://${BACKEND}/artifacts`);
  expect(res.ok(), `GET http://${BACKEND}/artifacts → ${res.status()}`).toBe(
    true,
  );
  const wire = (await res.json()) as { artifact: { artifact_id: string } }[];
  return [...new Set(wire.map((a) => a.artifact.artifact_id))];
}

/** `artifact_id` per rendered picker row, read off each row button's testid. */
async function renderedArtifactIds(list: Locator): Promise<string[]> {
  const buttons = list.locator(
    `li button[data-testid^="${ROW_TESTID_PREFIX}"]`,
  );
  return buttons.evaluateAll(
    (els, prefix) =>
      els.map((el) =>
        (el.getAttribute("data-testid") ?? "").slice(prefix.length),
      ),
    ROW_TESTID_PREFIX,
  );
}

/** Parses the leading `nodes: N` from the sr-only graph data summary. */
function parseNodeTotal(text: string): number {
  return Number(/nodes:\s*(\d+)/.exec(text)?.[1] ?? "NaN");
}

test.describe("artifact pane (live devserver)", () => {
  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  test("lists every ingested artifact + switches scope", async ({
    page,
    request,
  }, testInfo) => {
    await allowCors(page);
    const consoleErrors = collectBrowserErrors(page);

    // Provision the second row, then PIN the starting scope to it: the URL
    // override beats the largest-artifact default, so the ACTIVE row is known
    // and the inactive row the switch targets is therefore knowable.
    expect(await provisionScopeArtifact(request)).toBeGreaterThan(0);
    // Snapshot the tracked set BEFORE the page loads: a sibling spec ingesting
    // afterwards is an artifact this page could not have known about, so a set
    // read at assertion time would be a scheduling race, not a defect.
    const tracked = await trackedArtifactIds(request);
    expect(tracked).toContain(SCOPE_ARTIFACT.artifact_id);
    await page.goto(
      `${GRAPH_URL}?artifact_id=${SCOPE_ARTIFACT.artifact_id}&branch=${SCOPE_ARTIFACT.branch}`,
    );

    // The graph lays out by its own width (`graphLayout.ts`): the phone and
    // the narrow band hold the picker behind the Artifacts button of the bar,
    // as a box that opens over the canvas; the wide band shows it in the
    // docked column at the left.
    const viewport = page.viewportSize();
    if (viewport === null) throw new Error("no viewport");
    const band = graphLayoutFor(viewport.width, viewport.height).band;
    await expect(page.getByTestId("graph-frame")).toHaveAttribute(
      "data-graph-band",
      band,
    );
    const pane = page.getByTestId("artifact-pane");
    const bar = page.getByRole("toolbar", { name: "Graph boxes" });
    const artifactsButton = bar.getByRole("button", {
      name: "Artifacts",
      exact: true,
    });
    if (band === "wide") {
      await expect(bar).toHaveCount(0);
      await expect(
        page
          .getByRole("complementary", { name: "Graph tools" })
          .getByTestId("artifact-pane"),
      ).toBeVisible();
    } else {
      await expect(artifactsButton).toHaveAttribute("aria-expanded", "false");
      await expect(pane).toBeHidden();
      await artifactsButton.click();
      await expect(artifactsButton).toHaveAttribute("aria-expanded", "true");
      await expect(pane).toBeVisible();
      // The box's own Close button closes it and hands focus back to the
      // button that opened it.
      await pane.getByRole("button", { name: "Close", exact: true }).click();
      await expect(pane).toBeHidden();
      await expect(artifactsButton).toHaveAttribute("aria-expanded", "false");
      await expect(artifactsButton).toBeFocused();
      await artifactsButton.click();
      await expect(artifactsButton).toHaveAttribute("aria-expanded", "true");
    }
    await expect(pane).toBeVisible();
    const list = page.getByTestId("artifact-pane-list");
    await expect(list).toBeVisible({ timeout: 30_000 });
    const rows = list.locator("li");
    await expect(rows).not.toHaveCount(0);
    // Membership, never cardinality: the picker must list every tracked
    // artifact, and a count is satisfied by a set that swaps one member for
    // another. The polled value is the OMITTED set, so a failure names it.
    await expect
      .poll(
        async () => {
          const rendered = await renderedArtifactIds(list);
          return tracked.filter((id) => !rendered.includes(id));
        },
        {
          message: `artifact picker omits tracked artifacts (tracked: ${tracked.join(", ")})`,
          timeout: 15_000,
        },
      )
      .toEqual([]);
    const rowCount = await rows.count();

    await page.screenshot({
      path: `.playwright-mcp/fe3-${testInfo.project.name}.png`,
      fullPage: true,
    });

    const summary = page.getByTestId("graph-data-summary");
    await expect(summary).toBeVisible({ timeout: 30_000 });
    const initialTotal = parseNodeTotal((await summary.textContent()) ?? "");
    expect(initialTotal).toBeGreaterThan(0);

    // Pick a row that is NOT the currently-active scope, by IDENTITY
    // (`data-active`) — never by comparing a row's `graph_stats.node_count`
    // against the view's `graph_view.node_total`: those are DIFFERENT metrics
    // (raw vs decl-level-reduced counts, live-confirmed to diverge on this
    // corpus), so a magnitude-based pick is a brittle coincidence, not a real
    // identity check. Any non-active artifact is a valid scope switch target —
    // no need to wait on the lazy per-row stats fetch at all.
    const inactiveRow = rows
      .filter({ has: page.locator('button[data-active="false"]') })
      .first();
    await expect(inactiveRow).toBeVisible({ timeout: 15_000 });
    await inactiveRow.locator("button").click();
    // A pick from the bar's box closes the box; the docked column stays.
    if (band === "wide") await expect(pane).toBeVisible();
    else {
      await expect(pane).toBeHidden();
      await expect(artifactsButton).toHaveAttribute("aria-expanded", "false");
    }

    await expect
      .poll(async () => parseNodeTotal((await summary.textContent()) ?? ""), {
        timeout: 15_000,
      })
      .not.toBe(initialTotal);
    const switchedTotal = parseNodeTotal((await summary.textContent()) ?? "");
    expect(switchedTotal).toBeGreaterThanOrEqual(0);

    // Coverage renders an honest percentage — never `NaN` — for every row that
    // has resolved (a `—` placeholder is the only tolerated non-numeric state).
    for (let i = 0; i < rowCount; i += 1) {
      const coverageText =
        (await rows
          .nth(i)
          .locator('[data-testid$="-coverage"]')
          .textContent()) ?? "";
      expect(coverageText).not.toContain("NaN");
      expect(coverageText === "—" || /^\d+%$/.test(coverageText)).toBe(true);
    }

    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  test("surfaces an artifact-list failure as an error alert", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "error-surface check is viewport-agnostic — runs once",
    );
    await allowCors(page);
    await page.route("**/artifacts", (route) => route.abort());

    await page.goto(GRAPH_URL);

    const alert = page.getByTestId("artifact-pane-error");
    await expect(alert).toBeVisible({ timeout: 15_000 });
    await expect(alert).toHaveAttribute("data-tone", "error");
    await page.screenshot({
      path: `.playwright-mcp/fe3-error-${testInfo.project.name}.png`,
      fullPage: true,
    });
  });
});
