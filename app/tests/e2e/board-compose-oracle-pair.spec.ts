import type { Locator, Page } from "@playwright/test";
import { openPinnedBox } from "./card-box";
import { commentBox, seedPageBox } from "./recovery-store";
import { expect, test } from "./strict-page";
import {
  GRAPH_ROUTES,
  installTauriShellBridge,
  KANBAN_ROUTES,
} from "./tauri-shell-bridge";
import { workWrite, workWrites } from "./work-writes";

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const names = [
  "builder-with-a-long-name-for-the-line",
  "planner-with-another-long-name",
  "reviewer-with-a-long-name-for-the-recipient-region",
  "researcher-with-another-long-recipient-name",
];
const text = "A line that must stay visible.";
interface OldShows {
  text: string;
  words: string;
  fragments: { left: number; right: number; top: number; bottom: number }[];
  clipped: number;
  inside: boolean;
}

// Only the transport wrapper changes; the simultaneous visibility predicate must not.
async function lineShows(page: Page): Promise<OldShows> {
  return page.evaluate(
    `(() => {const b = document.querySelector('[data-testid="kanban-comment-form"] [data-testid="composer-to-line"]');
         const words = b.querySelector("[data-composer-to-words]");
         const area = b.closest("[data-card-dock]");
         const a = area.getBoundingClientRect();
         const r = b.getBoundingClientRect();
         const range = document.createRange();
         range.selectNodeContents(words);
         const fragments = [...range.getClientRects()].map(f => ({ left: f.left, right: f.right, top: f.top, bottom: f.bottom }));
         const left = Math.max(r.left, a.left + area.clientLeft);
         const right = Math.min(r.right, a.left + area.clientLeft + area.clientWidth);
         const top = Math.max(r.top, a.top + area.clientTop);
         const bottom = Math.min(r.bottom, a.top + area.clientTop + area.clientHeight);
         return {
           text: b.textContent,
           words: words.textContent,
           fragments,
           clipped: fragments.filter(f => f.left < left - 0.5 || f.right > right + 0.5 || f.top < top - 0.5 || f.bottom > bottom + 0.5).length,
           inside: r.left >= a.left - 0.5 && r.right <= a.right + 0.5 && r.top >= a.top - 0.5 && r.bottom <= a.bottom + 0.5,
         };})()`,
  );
}

function expectWholeNamesSeen(
  shows: Awaited<ReturnType<typeof lineShows>>,
  names: readonly string[],
): void {
  const said = JSON.stringify(shows);
  const whole = `To ${names.join(", ").replace(/, ([^,]*)$/, " and $1")}`;
  expect(shows.words, said).toBe(whole);
  expect(shows.text, said).toBe(whole);
  expect(shows.fragments.length, said).toBeGreaterThan(0);
  expect(shows.clipped, said).toBe(0);
  expect(shows.inside, said).toBe(true);
}

async function currentView(region: Locator) {
  return region.evaluate((el) => {
    const words = el.querySelector("[data-composer-to-words]")!;
    const range = document.createRange();
    range.selectNodeContents(words);
    const fragments = [...range.getClientRects()];
    const r = el.getBoundingClientRect();
    const form = el.closest("form")!;
    const hit = (node: Element) => {
      const b = node.getBoundingClientRect();
      return (
        b.width > 0 &&
        b.height > 0 &&
        [0.2, 0.5, 0.8].every((x) =>
          [0.2, 0.5, 0.8].every((y) => {
            const at = document.elementFromPoint(
              b.left + b.width * x,
              b.top + b.height * y,
            );
            return at === node || (at !== null && node.contains(at));
          }),
        )
      );
    };
    const controls = [
      form.querySelector("textarea")!,
      form.querySelector('button[type="submit"]')!,
      ...form.querySelectorAll(
        "fieldset[data-markdown-view] button, fieldset[data-markdown-view] input",
      ),
    ];
    const dock = form.closest("[data-card-dock]")!;
    return {
      words: words.textContent,
      count: fragments.length,
      visible: fragments.flatMap((f, i) =>
        f.top >= r.top && f.bottom <= r.bottom ? [i] : [],
      ),
      across: fragments.every((f) => f.left >= r.left && f.right <= r.right),
      hits: controls.length >= 3 && controls.every(hit),
      editor: {
        clientHeight: controls[0].clientHeight,
        scrollHeight: controls[0].scrollHeight,
      },
      dock: {
        clientHeight: dock.clientHeight,
        scrollHeight: dock.scrollHeight,
      },
      focused: el.matches(":focus"),
      shadow: getComputedStyle(el).boxShadow,
      top: el.scrollTop,
      clientHeight: el.clientHeight,
      scrollHeight: el.scrollHeight,
      end: el.scrollTop + el.clientHeight >= el.scrollHeight - 1,
    };
  });
}

async function settle(
  region: Locator,
  before: number,
  direction: "ArrowDown" | "ArrowUp",
) {
  return region.evaluate(
    (el, { before, direction }) =>
      new Promise<void>((resolve, reject) => {
        let previous = {
          top: el.scrollTop,
          height: el.clientHeight,
          scrollHeight: el.scrollHeight,
        };
        let unchanged = 0;
        let frame = 0;
        const timeout = setTimeout(() => {
          cancelAnimationFrame(frame);
          reject(
            new Error(
              `${direction} did not settle beyond ${before}: ${JSON.stringify(previous)}`,
            ),
          );
        }, 5000);
        const sample = () => {
          const current = {
            top: el.scrollTop,
            height: el.clientHeight,
            scrollHeight: el.scrollHeight,
          };
          unchanged =
            current.top === previous.top &&
            current.height === previous.height &&
            current.scrollHeight === previous.scrollHeight
              ? unchanged + 1
              : 0;
          previous = current;
          if (
            (direction === "ArrowDown"
              ? current.top > before
              : current.top < before) &&
            unchanged >= 3
          ) {
            clearTimeout(timeout);
            resolve();
          } else frame = requestAnimationFrame(sample);
        };
        frame = requestAnimationFrame(sample);
      }),
    { before, direction },
  );
}

test.skip(
  ({ viewport }) => viewport?.width !== 1280,
  "diagnostic sets its own window size",
);
test("diagnostic reports original simultaneous and current traversed recipient oracles independently", async ({
  page,
}, info) => {
  test.setTimeout(120_000);
  const key = `e2e-oracle-pair-${info.project.name}-${info.retry}-${Date.now().toString(36)}`;
  const made = workWrite("hylla_card_create", {
    card_id: key,
    author: "e2e-orchestrator",
    column: "backlog",
    title: "Recipient oracle comparison",
    body: "Owned diagnostic fixture.",
  }) as { node_id: string };
  for (const [agentId, body] of [
    ["e2e-builder-pair", "Built it."],
    ["e2e-reviewer-pair", "Reviewed it."],
    ...names.map((name) => [name, "Ready to receive."]),
  ]) {
    workWrites(
      [["hylla_card_comment", { card_id: key, agent_id: agentId, body }]],
      { cardKey: key, agentId },
    );
  }
  const id = made.node_id;
  await page.setViewportSize({ width: 420, height: 280 });
  await seedPageBox(page, commentBox(id), { to: JSON.stringify(names) });
  await installTauriShellBridge(page, BACKEND, {
    ...KANBAN_ROUTES,
    ...GRAPH_ROUTES,
    hylla_draft_get: "POST /draft_get",
    hylla_draft_save: "POST /draft_save",
    hylla_draft_clear: "POST /draft_clear",
  });
  await page.goto("/?artifact_id=hylla-fixture/e2e-seed&branch=main");
  const hylla = page.getByRole("complementary", { name: "Hylla" });
  await expect(hylla).toBeVisible();
  const unfold = hylla.getByRole("button", { name: "Show Hylla" });
  if (await unfold.isVisible()) await unfold.click();
  await hylla
    .getByRole("toolbar", { name: "Hylla panels" })
    .getByRole("button", { name: "Board" })
    .click();
  const side = page.locator('aside [data-feature-surface="kanban"]');
  const opener = side.locator(`[data-board-card-id="${id}"]`);
  await expect(opener).toBeAttached({ timeout: 60_000 });
  await opener.scrollIntoViewIfNeeded();
  await opener.click();
  // Below 768 px an open card takes the window's full width, out of the sidebar.
  const detail = page
    .locator("main [data-full-width-card]")
    .getByTestId("kanban-card-detail");
  await expect(detail).toBeVisible();
  await openPinnedBox(detail);
  const form = detail.getByTestId("kanban-comment-form");
  await form.locator("textarea").fill(text);
  const readStored = async () => {
    const response = await page.request.post(`http://${BACKEND}/draft_get`, {
      data: { card_id: id },
    });
    expect(response.ok()).toBe(true);
    return response.json();
  };
  await expect.poll(readStored).toMatchObject({ text, to: names });
  const region = form.locator("[data-composer-recipient-scroll]");
  for (
    let i = 0;
    i < 80 && !(await region.evaluate((el) => el === document.activeElement));
    i++
  )
    await page.keyboard.press("Tab");
  await expect(region).toBeFocused();
  await page.keyboard.press("Home");
  await expect.poll(() => region.evaluate((el) => el.scrollTop)).toBe(0);

  const failures: { check: string; error: string }[] = [];
  const collect = (check: string, action: () => void) => {
    try {
      action();
    } catch (error) {
      failures.push({ check, error: String(error) });
    }
  };
  const stops: unknown[] = [];
  const coverage: Record<string, unknown> = {};
  let initial: boolean | undefined;
  const whole = `To ${names.join(", ").replace(/, ([^,]*)$/, " and $1")}`;
  let downReachedEnd = false;
  for (const direction of ["ArrowDown", "ArrowUp"] as const) {
    const seen = new Set<number>();
    if (direction === "ArrowUp" && !downReachedEnd) {
      coverage[direction] = {
        complete: false,
        reason: "incomplete-from-end: down never reached end",
      };
      continue;
    }
    try {
      const started = Date.now();
      let reachedBoundary = false;
      for (let step = 0; step < 128 && Date.now() - started < 10_000; step++) {
        const beforePair = await region.evaluate((el) => ({
          top: el.scrollTop,
          clientHeight: el.clientHeight,
          scrollHeight: el.scrollHeight,
        }));
        const old = await lineShows(page);
        const view = await currentView(region);
        const afterPair = await region.evaluate((el) => ({
          top: el.scrollTop,
          clientHeight: el.clientHeight,
          scrollHeight: el.scrollHeight,
        }));
        const offsetExtentStable =
          beforePair.top === view.top &&
          afterPair.top === view.top &&
          beforePair.clientHeight === view.clientHeight &&
          afterPair.clientHeight === view.clientHeight &&
          beforePair.scrollHeight === view.scrollHeight &&
          afterPair.scrollHeight === view.scrollHeight;
        if (!offsetExtentStable) {
          stops.push({
            direction,
            step,
            invalid: "offset/extent changed across oracle pair",
            beforePair,
            old,
            current: view,
            afterPair,
          });
          throw new Error(
            "Invalid paired sample: offset/extent changed across evaluations",
          );
        }
        const oldChecks = {
          words: old.words === whole,
          text: old.text === whole,
          fragments: old.fragments.length > 0,
          clipped: old.clipped === 0,
          inside: old.inside === true,
        };
        const oldPass = Object.values(oldChecks).every(Boolean);
        if (initial === undefined) initial = oldPass;
        collect(`old-${direction}-${view.top}`, () =>
          expectWholeNamesSeen(old, names),
        );
        const newChecks = {
          words: view.words === whole,
          across: view.across,
          editorFit: view.editor.clientHeight >= view.editor.scrollHeight,
          dockFit: view.dock.scrollHeight <= view.dock.clientHeight,
          hits: view.hits,
          focused: view.focused,
          focusRing: view.shadow !== "none",
        };
        for (const [check, passed] of Object.entries(newChecks)) {
          collect(`new-${direction}-${view.top}-${check}`, () =>
            expect(passed).toBe(true),
          );
        }
        for (const i of view.visible) seen.add(i);
        const stop = {
          direction,
          comparison:
            "offset/extent stable comparative sample; not atomic geometry",
          old,
          oldChecks,
          oldAllChecksPass: oldPass,
          current: view,
          newChecks,
          seen: [...seen],
        };
        stops.push(stop);
        console.log("oracle-pair-stop", JSON.stringify(stop));
        if (
          (direction === "ArrowDown" && view.end) ||
          (direction === "ArrowUp" && view.top === 0)
        ) {
          reachedBoundary = true;
          if (direction === "ArrowDown") downReachedEnd = true;
          const complete = seen.size === view.count;
          coverage[direction] = {
            complete,
            seen: [...seen],
            count: view.count,
            top: view.top,
          };
          collect(`new-${direction}-coverage`, () =>
            expect(seen.size).toBe(view.count),
          );
          await page.keyboard.press(direction);
          const edgeTop = await region.evaluate((el) => el.scrollTop);
          collect(`new-${direction}-edge`, () =>
            expect(edgeTop).toBe(view.top),
          );
          await expect(region).toBeFocused();
          break;
        }
        await page.keyboard.press(direction);
        await settle(region, view.top, direction);
      }
      if (!reachedBoundary) {
        throw new Error(
          "INCOMPLETE: exhausted 128 stops or 10000ms leg budget before boundary",
        );
      }
    } catch (error) {
      failures.push({ check: `new-${direction}-walk`, error: String(error) });
      coverage[direction] = {
        complete: false,
        seen: [...seen],
        error: String(error),
      };
    }
  }
  try {
    const stored = await page.evaluate(async (id) => {
      const modulePath = "/src/lib/hylla/client.ts";
      const { createHyllaClient } = await import(/* @vite-ignore */ modulePath);
      return createHyllaClient().kanbanDraftGet({ card_id: id });
    }, id);
    expect(stored).toMatchObject({ text, to: names });
    await form
      .getByRole("button", { name: "Send comment", exact: true })
      .click();
    await expect(form.locator("textarea")).toHaveValue("");
    await expect.poll(readStored).toBeNull();
    coverage.roundtrip = { cleared: true };
  } catch (error) {
    failures.push({ check: "roundtrip", error: String(error) });
  }
  const report = {
    diagnosticOnly: true,
    productVerdict: "NOT AN ACCEPTANCE RUN",
    id,
    names,
    oldAllChecksPassAtInitial: initial,
    coverage,
    failures,
    stops,
  };
  console.log("oracle-pair-report", JSON.stringify(report));
  await info.attach("oracle-pair-report", {
    body: JSON.stringify(report, null, 2),
    contentType: "application/json",
  });
  const screenshot = info.outputPath("oracle-pair-final-position.png");
  await page.screenshot({ path: screenshot });
  await info.attach("oracle-pair-final-position", {
    path: screenshot,
    contentType: "image/png",
  });
});
