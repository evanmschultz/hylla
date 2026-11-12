import path from "node:path";
import { runSeeder } from "../global-setup";
import { BACKEND_URL, backendRoute } from "./backend";
import { wholeColumnDrawn } from "./board-tile";
import { openCardHeader } from "./card-box";
import { collectBrowserErrors, collectPageErrors } from "./console-collectors";
import { expect, type Page, test } from "./protocol-capture";

/**
 * Kanban board UI vs the LIVE devserver (never a fixture/binding-less build;
 * HYLLA.md §9). The board is a read of the WORK GRAPH (`GET /kanban_board`,
 * `work.db`) with columns from the declaration in `settings.db`; run status comes
 * from the event log (`GET /workflow_events`).
 *
 * SEED CONTRACT — `runSeeder` (global-setup.ts) runs `kanban_demo` into the
 * devserver's `--settings-db`, then `devserver --project-logged-runs` projects
 * those runs into its `--work-db` through the runtime's own projection. Three
 * runs per seed, under literal workflow ids:
 *   `wf-complete` (completed, 4 steps `done`),
 *   `wf-failed`   (failed: `s0`,`s1` `done`, `s2` `failed`),
 *   `wf-inflight` (running: one card each in `running`, `waiting_on_human`, `blocked`).
 * `playwright.config.ts` exports both paths; either unset means the dbs were
 * seeded out-of-band and the live-update leg self-skips.
 *
 * No artifact scope applies: the work graph holds runs, not corpus artifacts,
 * and only this spec seeds runs. Every seed mints fresh run ids, so a re-seed
 * adds runs and never rewrites one an assertion holds. Live-update selects the
 * exact new work-graph run, independently of event-feed status.
 *
 * CORS NOTE (mirrors graph-data.spec.ts): {@link allowCors} performs the REAL
 * backend request server-side (`route.fetch`) and only ADDS the ACAO header —
 * bytes are 100% live-devserver, no mock.
 */

// Resolved, not pinned: `HYLLA_E2E_PORT_OFFSET` moves the devserver, and a
// literal address here would leave the CORS passthrough and the
// unreachable-leg abort route matching nothing while still reporting green.
const DEVSERVER = BACKEND_URL;
const KANBAN_URL = "/kanban.html";

/** The `GET /kanban_board` fields these assertions read. */
interface BoardDto {
  columns: { name: string; position: number }[];
  runs: { run_id: string; workflow: string }[];
  cards: { id: string; run_id: string; step_key: string; column: string }[];
}

/** Reads the board straight from the devserver — the oracle the DOM is held to. */
async function fetchBoard(page: Page): Promise<BoardDto> {
  const res = await page.request.get(`${DEVSERVER}/kanban_board`);
  expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
  return (await res.json()) as BoardDto;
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

/** Opens the run selector and picks the newest run of `status` (radix Select →
 * role=combobox trigger, role=option items carrying `data-run-status`). */
async function pickRun(page: Page, status: string): Promise<void> {
  await page.getByTestId("kanban-run-select").click();
  await page
    .locator(`[role="option"][data-run-status="${status}"]`)
    .first()
    .click();
  await expect(
    page.locator(`[data-slot="badge"][data-run-status="${status}"]`),
  ).toBeVisible();
}

/** Resolve the visible workflow/id label against full board ids, never recency. */
async function pickExactRun(
  page: Page,
  board: BoardDto,
  runId: string,
): Promise<void> {
  const run = board.runs.find((r) => r.run_id === runId);
  if (!run) throw new Error(`run ${runId} is not in the work graph`);
  const label = `#${runId.slice(-6)}`;
  expect(
    board.runs
      .filter(
        (r) =>
          r.workflow === run.workflow && `#${r.run_id.slice(-6)}` === label,
      )
      .map((r) => r.run_id),
    "visible workflow/id label must map to exactly the requested full run id",
  ).toEqual([runId]);
  await page.getByTestId("kanban-run-select").click();
  const option = page
    .getByRole("option")
    .filter({ has: page.getByText(run.workflow, { exact: true }) })
    .filter({ has: page.getByText(label, { exact: true }) });
  await expect(option).toHaveCount(1);
  await expect(option).not.toHaveAttribute("data-run-status", /.+/);
  await option.click();
}

/** `column/card-id` for every card the strip shows, sorted. */
async function shownPlacements(page: Page): Promise<string[]> {
  const pairs = await page
    .locator("[data-column] [data-card-id]")
    .evaluateAll((cards) =>
      cards.map(
        (c) =>
          `${c.closest("[data-column]")?.getAttribute("data-column")}/${c.getAttribute("data-card-id")}`,
      ),
    );
  return pairs.sort();
}

/**
 * Holds the strip to the work graph: every card of the run on screen, in the
 * column the work graph places it, and nothing else. The run is read off a shown
 * card, so the check follows whatever the selector picked.
 */
async function expectStripMatchesWorkGraph(page: Page): Promise<string> {
  const firstId = await page
    .locator("[data-column] [data-card-id]")
    .first()
    .getAttribute("data-card-id");
  const board = await fetchBoard(page);
  const runId = board.cards.find((c) => c.id === firstId)?.run_id;
  if (runId === undefined)
    throw new Error(`shown card ${firstId} is not in the work graph`);
  const run = board.cards.filter((c) => c.run_id === runId);
  const expected = run.map((c) => `${c.column}/${c.id}`).sort();
  // A run's steps come after a column's board cards, so in a long column they
  // are drawn only once the column is scrolled to its end.
  for (const column of new Set(run.map((c) => c.column)))
    await wholeColumnDrawn(page, column);
  expect(await shownPlacements(page)).toEqual(expected);
  return runId;
}

/** How many runs the run selector offers, as a person opening it sees. */
async function runCount(page: Page): Promise<number> {
  await page.getByTestId("kanban-run-select").click();
  const n = await page.locator('[role="option"]').count();
  await page.keyboard.press("Escape");
  await expect(page.locator('[role="option"]')).toHaveCount(0);
  return n;
}

test.describe("kanban board (live devserver)", () => {
  // Drain in-flight CORS-passthrough routes before teardown: the ~1s poll keeps
  // firing, so a `route.fetch()` can race the page close (see graph-data.spec.ts).
  test.afterEach(async ({ page }) => {
    await page.unrouteAll({ behavior: "ignoreErrors" });
  });

  test("renders the declared columns and each run's projected cards with zero console errors", async ({
    page,
  }, testInfo) => {
    await allowCors(page);
    const consoleErrors = collectBrowserErrors(page);

    await page.goto(KANBAN_URL);
    await expect(page.getByTestId("kanban-run-select")).toBeVisible({
      timeout: 30_000,
    });
    await expect(page.getByTestId("kanban-board")).toBeVisible();

    // Columns are the declaration's, in declared order — the spec names none.
    const board = await fetchBoard(page);
    const declared = [...board.columns]
      .sort((a, b) => a.position - b.position)
      .map((c) => c.name);
    expect(declared.length).toBeGreaterThan(0);
    await expect
      .poll(() =>
        page
          .locator('[data-testid="kanban-board"] [data-column]')
          .evaluateAll((cols) =>
            cols.map((c) => c.getAttribute("data-column")),
          ),
      )
      .toEqual(declared);

    await page.getByTestId("kanban-run-select").click();
    expect(
      await page.locator('[role="option"]').count(),
    ).toBeGreaterThanOrEqual(3);
    await page.keyboard.press("Escape");

    await pickRun(page, "completed");
    await expect(
      page.locator('[data-column="done"] [data-step-key]'),
    ).toHaveCount(4);
    await expect(
      page.locator('[data-column="failed"] [data-step-key]'),
    ).toHaveCount(0);
    await expectStripMatchesWorkGraph(page);

    await pickRun(page, "failed");
    await expect(
      page.locator('[data-column="failed"] [data-step-key="s2"]'),
    ).toHaveCount(1);
    await expect(
      page.locator('[data-column="done"] [data-step-key]'),
    ).toHaveCount(2);
    await expectStripMatchesWorkGraph(page);

    await pickRun(page, "running");
    await expect(
      page.locator('[data-column="running"] [data-step-key="running_step"]'),
    ).toHaveCount(1);
    await wholeColumnDrawn(page, "waiting_on_human");
    await expect(
      page.locator(
        '[data-column="waiting_on_human"] [data-step-key="approval_step"]',
      ),
    ).toHaveCount(1);
    await expect(
      page.locator('[data-column="blocked"] [data-step-key="blocked_step"]'),
    ).toHaveCount(1);
    await expectStripMatchesWorkGraph(page);

    await page.screenshot({
      path: `.playwright-mcp/kanban-${testInfo.project.name}.png`,
      fullPage: true,
    });

    // No error surface on the happy path; console clean.
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
  });

  test("card detail panel opens on the projected card and returns focus on close", async ({
    page,
  }) => {
    await allowCors(page);
    await page.goto(KANBAN_URL);
    await expect(page.getByTestId("kanban-run-select")).toBeVisible({
      timeout: 30_000,
    });
    await pickRun(page, "running");
    await wholeColumnDrawn(page, "waiting_on_human");

    const card = page.locator(
      '[data-column="waiting_on_human"] [data-step-key="approval_step"]',
    );
    await expect(card).toHaveCount(1);
    const cardId = await card.getAttribute("data-card-id");
    if (cardId === null) throw new Error("card button carries no data-card-id");
    const runId = (await fetchBoard(page)).cards.find(
      (c) => c.id === cardId,
    )?.run_id;
    expect(runId, `card ${cardId} is not in the work graph`).toBeDefined();

    await card.click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail).toBeVisible();
    await expect(detail).toHaveAttribute("data-card-id", cardId);
    await expect(
      detail.getByRole("heading", { name: "approval_step" }),
    ).toBeVisible();
    // Where the card is, in the header the person opens (DL-605 item 3).
    await openCardHeader(detail);
    await expect(detail).toContainText(`Run ${runId} · Waiting on you`);
    // A projected card carries no thread: no "Comments" heading over none,
    // and the outcome it waits for is said rather than left blank.
    await expect(
      detail.getByRole("heading", { name: /^Comments/ }),
    ).toHaveCount(0);
    await expect(detail.getByText("No comments.")).toHaveCount(0);
    await expect(detail.getByText("No questions.")).toHaveCount(0);
    await expect(detail.getByText("No outcome yet.")).toBeVisible();

    await page.keyboard.press("Escape");
    await expect(detail).toBeHidden();
    await expect(card).toBeFocused();
  });

  test("375: columns scroll horizontally with no body overflow", async ({
    page,
  }, testInfo) => {
    // Column strip is the only horizontal scroller; the page body must not grow a
    // horizontal scrollbar. Asserted at every viewport, strongest at 375.
    await allowCors(page);
    await page.goto(KANBAN_URL);
    await expect(page.getByTestId("kanban-board")).toBeVisible({
      timeout: 30_000,
    });
    await expect(page.locator("[data-column]").first()).toBeVisible();

    const bodyOverflows = await page.evaluate(() => {
      const el = document.scrollingElement ?? document.documentElement;
      return el.scrollWidth > el.clientWidth + 1;
    });
    expect(bodyOverflows, "page body must not overflow horizontally").toBe(
      false,
    );

    // The strip is the columns' own parent, so an alert above it is never measured instead.
    const stripScrollable = await page.evaluate(() => {
      const strip = document.querySelector(
        '[data-testid="kanban-board"] [data-column]',
      )?.parentElement;
      if (!strip) return false;
      return strip.scrollWidth > strip.clientWidth;
    });
    // Only enforced at the narrowest viewport, where a 78% column width means
    // any two declared columns overflow.
    if (testInfo.project.name === "mobile-375x667") {
      expect(
        stripScrollable,
        "column strip must scroll horizontally at 375",
      ).toBe(true);
    }
  });

  test("backend unreachable → error banners, no crash", async ({ page }) => {
    const pageErrors = collectPageErrors(page);

    // Fail every backend call — both pollers must catch the rejection, each
    // surface its own retained banner, and keep the page alive.
    await page.route(backendRoute(), (route) => route.abort());
    await page.goto(KANBAN_URL);

    const board = page.getByTestId("kanban-error");
    const feed = page.getByTestId("kanban-feed-error");
    await expect(board).toBeVisible({ timeout: 30_000 });
    await expect(board).toHaveAttribute("role", "alert");
    await expect(board).toHaveAttribute("data-tone", "error");
    await expect(feed).toBeVisible();
    await expect(feed).toHaveAttribute("data-tone", "error");
    await expect(page.getByRole("heading", { name: "Board" })).toBeVisible();
    await expect(page.getByTestId("kanban-board")).toHaveCount(0);
    expect(pageErrors, pageErrors.join("\n")).toHaveLength(0);
  });

  test("live-update: a run projected out-of-process lands on the open board", async ({
    page,
  }, testInfo) => {
    // SEEDER-CONCURRENCY GUARD: kanban_demo mints deterministic EventIds (ms +
    // counter, no entropy), so two seeders on ONE settings.db in the same ms
    // collide on the append-only PK. The base seed runs once in global-setup.ts;
    // this is the only mid-test re-seed, so it runs in ONE project. The behaviour
    // is viewport-independent.
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "live-update re-seed runs once (desktop project) to avoid concurrent seeders on one db",
    );
    const settingsDb = process.env.HYLLA_SETTINGS_DB;
    const workDb = process.env.HYLLA_WORK_DB;
    if (!settingsDb || !workDb) {
      test.skip(
        true,
        "set HYLLA_SETTINGS_DB and HYLLA_WORK_DB to the devserver's --settings-db/--work-db to run the live-update leg",
      );
      return;
    }
    // Two out-of-process seeder runs sit inside this test.
    test.setTimeout(180_000);

    await page.clock.install({ time: new Date("2026-01-01T00:00:00Z") });
    await allowCors(page);
    await page.goto(KANBAN_URL);
    await expect(page.getByTestId("kanban-run-select")).toBeVisible({
      timeout: 30_000,
    });
    // No debug counts on the board (B9): runs are what its selector offers.
    await expect(page.getByTestId("kanban-footer")).toHaveCount(0);

    // A completed baseline makes choosing the old completed run a real control.
    await pickRun(page, "completed");
    await expect(
      page.locator('[data-column="done"] [data-card-id]'),
    ).toHaveCount(4);
    await expectStripMatchesWorkGraph(page);
    const beforeRuns = await runCount(page);
    expect(beforeRuns).toBeGreaterThan(0);
    const beforeBoard = await fetchBoard(page);
    const beforeCards = new Set(beforeBoard.cards.map((c) => c.id));
    const beforeIds = new Set(beforeBoard.runs.map((r) => r.run_id));

    let releaseEvents!: () => void;
    const released = new Promise<void>((resolve) => {
      releaseEvents = resolve;
    });
    let held = false;
    let gateOpen = false;
    const heldRequests: string[] = [];
    const openGate = () => {
      gateOpen = true;
      releaseEvents();
    };
    try {
      // Only the real event response waits; board polling stays live.
      await page.route(
        backendRoute("/workflow_events(?:\\?|$)"),
        async (route) => {
          const response = await route.fetch();
          expect(response.ok(), `event feed → ${response.status()}`).toBe(true);
          if (!gateOpen) {
            heldRequests.push(route.request().url());
            held = true;
            await released;
          }
          await route.fulfill({
            response,
            headers: {
              ...response.headers(),
              "access-control-allow-origin": "*",
            },
          });
        },
      );
      // An installed route alone does not rule out an earlier escaped poll.
      await page.clock.pauseAt(new Date("2026-01-02T00:00:00Z"));
      await expect.poll(() => held).toBe(true);
      await expect(page.getByTestId("kanban-feed-error")).toHaveCount(0);

      // cwd = workspace root (parent of app/), the same cwd as the base seed.
      runSeeder(
        "kanban re-seed",
        settingsDb,
        workDb,
        path.resolve(process.cwd(), ".."),
      );

      // Backend work does not spend the held feed's browser-side deadline.
      await page.clock.fastForward(1000);
      // Board-level growth: new runs reach the page through the ~1s board poll.
      await expect
        .poll(() => runCount(page), { timeout: 10_000 })
        .toBeGreaterThan(beforeRuns);

      const afterBoard = await fetchBoard(page);
      const newRuns = afterBoard.runs.filter((r) => !beforeIds.has(r.run_id));
      const completed = newRuns.filter((r) => r.workflow === "wf-complete");
      expect(completed).toHaveLength(1);
      const newRunId = completed[0].run_id;
      const newCards = afterBoard.cards.filter((c) => c.run_id === newRunId);
      expect(newCards).toHaveLength(4);
      expect(newCards.every((c) => c.column === "done")).toBe(true);
      await testInfo.attach("kanban-event-boundary", {
        contentType: "application/json",
        body: JSON.stringify({
          heldRequests,
          beforeRunIds: [...beforeIds],
          newRuns,
          oldCardIds: [...beforeCards],
          newCards,
        }),
      });

      await expect(page.getByTestId("kanban-feed-error")).toHaveCount(0);
      // The board's exact new run must be selectable without event metadata.
      await pickExactRun(page, afterBoard, newRunId);
      const done = page.locator('[data-column="done"] [data-card-id]');
      await expect(done).toHaveCount(4);
      const fresh = await done.evaluateAll((cards) =>
        cards.map((c) => c.getAttribute("data-card-id") ?? ""),
      );
      // Selection and exact shown ids are observed before the delayed feed is
      // released. A red below is freshness, never an unreleased-route timeout.
      openGate();
      await testInfo.attach("kanban-event-selection", {
        contentType: "application/json",
        body: JSON.stringify({ runId: newRunId, shownCardIds: fresh }),
      });
      for (const id of fresh) {
        expect(id, "card button carries no data-card-id").not.toBe("");
        expect(beforeCards.has(id), `card ${id} predates the re-seed`).toBe(
          false,
        );
      }
      expect(await shownPlacements(page)).toEqual(
        newCards.map((c) => `${c.column}/${c.id}`).sort(),
      );
      expect(await expectStripMatchesWorkGraph(page)).toBe(newRunId);
    } finally {
      openGate();
      await page.unrouteAll({ behavior: "wait" });
    }
  });
});
