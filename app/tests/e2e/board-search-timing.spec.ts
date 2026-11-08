import { writeFileSync } from "node:fs";
import { loadavg } from "node:os";
import { BACKEND_URL } from "./backend";
import {
  type BrowserContext,
  expect,
  type Page,
  test,
} from "./protocol-capture";
import { workWrites } from "./work-writes";

/**
 * Typing to result in the board's search box, before and after it asked the
 * host (DL-546 item 4, DL-547): main's page, which filtered the board it had
 * already read, against this branch's, which asks the board search after a
 * pause in typing. Both run on one seeded board of 300 cards with comments,
 * in turns, order swapped each pair.
 *
 * Counted work is what decides: requests per keystroke, and the rows the host
 * says it read. Wall time and load are recorded and shown, never gated, so
 * nothing here fails on a time.
 *
 * Opt-in, as it seeds 300 cards: set `HYLLA_TIMING_OLD_URL` to a server of
 * main's front end pointed at this run's devserver, and `HYLLA_TIMING_OUT`
 * to where the JSON goes.
 */

const OLD_URL = process.env.HYLLA_TIMING_OLD_URL;
const OUT = process.env.HYLLA_TIMING_OUT;
const ORCH = "e2e-orchestrator";
const CARDS = 300;
const PAIRS = 7;
/** Milliseconds between keys: a quick typist. */
const KEY_GAP_MS = 60;
/** On one card only. Its prefix is on five others, so the last key matters. */
const WORD = "quillwort";
const NEAR = "quillworm";

interface Run {
  side: "old" | "new";
  pair: number;
  first: boolean;
  /** Last key down to the final result on screen. */
  lastKeyToResultMs: number;
  /** First key down to the final result on screen. */
  firstKeyToResultMs: number;
  keystrokes: number;
  searchRequests: number;
  boardReads: number;
  hostBoardRowsRead: number;
  hostKeywordHitsRead: number;
  load1m: number;
}

/**
 * Thirty cards and their comments per batch, one batch per serve session.
 * A session answers its calls concurrently, so batches sent together race
 * each other's writes and the work graph refuses the loser.
 */
function seed(tag: string): void {
  const per = 30;
  for (let from = 0; from < CARDS; from += per) {
    const items: Record<string, unknown>[] = [];
    for (let i = from; i < Math.min(CARDS, from + per); i++) {
      const key = `${tag}-${i}`;
      const word = i === 0 ? WORD : i <= 5 ? NEAR : "fern";
      items.push(
        {
          op: "create",
          card_key: key,
          column: "backlog",
          title: `Timing card ${i}`,
          body: `Seeded for the search timing run: ${word} number ${i}.`,
        },
        { op: "comment", card_key: key, body: `First note on card ${i}.` },
        {
          op: "comment",
          card_key: key,
          body: `Second note: the release of card ${i} waits.`,
        },
      );
    }
    workWrites([["hylla_board_batch", { author: ORCH, items }]]);
  }
}

/** One run on its own page, so no listener outlives it. */
async function measure(
  context: BrowserContext,
  base: string,
  side: Run["side"],
  pair: number,
  first: boolean,
): Promise<Run> {
  const page = await context.newPage();
  try {
    return await measureOn(page, base, side, pair, first);
  } finally {
    await page.close();
  }
}

async function measureOn(
  page: Page,
  base: string,
  side: Run["side"],
  pair: number,
  first: boolean,
): Promise<Run> {
  await page.goto(`${base}/kanban.html`);
  // Folded behind its magnifier in the header row (DL-557) where the page
  // has one; an older page shows the box at once.
  const open = page.getByTestId("kanban-search-open");
  const finder = page.getByTestId("kanban-finder");
  await expect(open.or(finder).first()).toBeVisible({ timeout: 30_000 });
  if (await open.isVisible()) await open.click();
  const shown = page.getByTestId("kanban-shown");
  await expect(shown)
    .toHaveText(/^(\d+) of \1 cards$/, { timeout: 30_000 })
    .catch(async (e: unknown) => {
      await page.screenshot({ path: `${OUT}.${side}-unready.png` });
      throw e;
    });
  const total = Number((await shown.textContent())?.split(" ")[0]);
  expect(total, "the seeded board is read").toBeGreaterThanOrEqual(CARDS);
  const box = page.getByRole("searchbox", { name: "Search cards" });
  await box.click();

  let searchRequests = 0;
  let boardReads = 0;
  let rows = 0;
  let hits = 0;
  const pending: Promise<void>[] = [];
  page.on("request", (r) => {
    if (r.url().endsWith("/board_search")) searchRequests++;
    if (r.url().endsWith("/kanban_board")) boardReads++;
  });
  page.on("response", (r) => {
    if (!r.url().endsWith("/board_search")) return;
    pending.push(
      r.json().then((a: { filtered?: Record<string, number> }) => {
        rows += a.filtered?.board_rows_read ?? Number.NaN;
        hits += a.filtered?.keyword_hits_read ?? Number.NaN;
      }),
    );
  });

  // Each key down is stamped; from the last, every frame checks for the
  // final answer: one card, and nothing still being asked.
  await page.evaluate((want) => {
    const w = window as unknown as { __t: { keys: number[]; done: number } };
    w.__t = { keys: [], done: 0 };
    const input = document.querySelector('[data-testid="kanban-search"]');
    input?.addEventListener(
      "keydown",
      () => w.__t.keys.push(performance.now()),
      {
        capture: true,
      },
    );
    const tick = () => {
      const s = document.querySelector('[data-testid="kanban-shown"]');
      if (
        w.__t.keys.length === want &&
        s?.getAttribute("aria-busy") !== "true" &&
        /^1 of \d+ cards$/.test(s?.textContent ?? "")
      ) {
        w.__t.done = performance.now();
        return;
      }
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  }, WORD.length);
  await page.keyboard.type(WORD, { delay: KEY_GAP_MS });
  await expect
    .poll(() =>
      page.evaluate(
        () => (window as unknown as { __t: { done: number } }).__t.done,
      ),
    )
    .toBeGreaterThan(0);
  // A tail as long as the pause, so a late request is still counted.
  await page.waitForTimeout(500);
  await Promise.all(pending);
  const t = await page.evaluate(
    () => (window as unknown as { __t: { keys: number[]; done: number } }).__t,
  );
  await expect(page.locator("[data-column] [data-board-card-id]")).toHaveCount(
    1,
  );
  return {
    side,
    pair,
    first,
    lastKeyToResultMs: t.done - (t.keys.at(-1) ?? Number.NaN),
    firstKeyToResultMs: t.done - (t.keys[0] ?? Number.NaN),
    keystrokes: t.keys.length,
    searchRequests,
    boardReads,
    hostBoardRowsRead: rows,
    hostKeywordHitsRead: hits,
    load1m: loadavg()[0] ?? Number.NaN,
  };
}

function summary(runs: Run[], side: Run["side"]) {
  const pick = (f: (r: Run) => number) => {
    const v = runs
      .filter((r) => r.side === side)
      .map(f)
      .sort((a, b) => a - b);
    const mid = v.length >> 1;
    const median =
      v.length % 2 === 1 ? v[mid] : ((v[mid - 1] ?? 0) + (v[mid] ?? 0)) / 2;
    return { median, min: v[0], max: v.at(-1) };
  };
  return {
    lastKeyToResultMs: pick((r) => r.lastKeyToResultMs),
    firstKeyToResultMs: pick((r) => r.firstKeyToResultMs),
    searchRequestsPerKeystroke: pick((r) => r.searchRequests / r.keystrokes),
    hostRowsReadPerTypedQuery: pick(
      (r) => r.hostBoardRowsRead + r.hostKeywordHitsRead,
    ),
    boardReadsWhileTyping: pick((r) => r.boardReads),
    load1m: pick((r) => r.load1m),
  };
}

test("typing to result, main's search box against this branch's", async ({
  context,
}, testInfo) => {
  test.skip(
    OLD_URL === undefined || OUT === undefined,
    "opt-in: set HYLLA_TIMING_OLD_URL and HYLLA_TIMING_OUT",
  );
  test.skip(
    testInfo.project.name !== "desktop-1280x800",
    "measured on the desktop layout",
  );
  test.setTimeout(600_000);
  const newUrl = testInfo.project.use.baseURL ?? "";
  seed(`timing-${Date.now()}`);
  const runs: Run[] = [];
  for (let pair = 1; pair <= PAIRS; pair++) {
    const order: Run["side"][] =
      pair % 2 === 1 ? ["old", "new"] : ["new", "old"];
    for (const [i, side] of order.entries())
      runs.push(
        await measure(
          context,
          side === "old" ? (OLD_URL ?? "") : newUrl,
          side,
          pair,
          i === 0,
        ),
      );
  }
  const result = {
    what: "board search box: typing to result, 300 seeded cards with two comments each",
    backend: BACKEND_URL,
    word: WORD,
    keyGapMs: KEY_GAP_MS,
    pairs: PAIRS,
    old: summary(runs, "old"),
    new: summary(runs, "new"),
    runs,
  };
  writeFileSync(OUT ?? "", `${JSON.stringify(result, null, 2)}\n`);
  // Counted work is checked; time is only shown.
  for (const r of runs) {
    expect(r.keystrokes, `${r.side} pair ${r.pair}`).toBe(WORD.length);
    if (r.side === "old") expect(r.searchRequests).toBe(0);
    else expect(r.searchRequests).toBeGreaterThan(0);
  }
});
