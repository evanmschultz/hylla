import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import type { NodeResult, Result } from "axe-core";

import { installTauriShellBridge } from "./tauri-shell-bridge";

/**
 * Automated accessibility floor (RULE ZERO §2), scanned against the LIVE
 * devserver through the real `/graph.html` window.
 *
 * SCOPE IS PINNED to the seeded fixture: `useGraphData` otherwise takes the
 * LARGEST artifact by node_count, and the corpus is shared and mutable, so an
 * unpinned scan silently changes page as other specs ingest.
 *
 * AXE SEES ROUGHLY A QUARTER OF WCAG and NONE of the dyslexia metrics Rule Zero
 * §1 is actually about (line length, line height, weight, progressive
 * disclosure). A green run here means "no broken markup", never "usable
 * non-visually" — and the Cosmos canvas is ONE opaque node to it.
 *
 * `@axe-core/playwright` is pinned EXACT, not caretted: a rule ADDED in a minor
 * turns this gate red with no change of ours, so the version is a deliberate
 * input to the verdict rather than whatever resolved today.
 */

const WCAG_TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"] as const;

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

/** The `--seed-fixture` artifact, the one scope the harness guarantees. */
const GRAPH_URL = "/graph.html?artifact_id=hylla-fixture/e2e-seed&branch=main";

interface CosmosSeam {
  readonly ready: boolean;
}
type CosmosWindow = Window & { __hyllaCosmos?: CosmosSeam };

/**
 * Scan only once the renderer has settled, or the HUD is still mounting.
 *
 * ORDER IS LOAD-BEARING. Vite forces ONE full reload when it finishes
 * discovering dependencies, which destroys the execution context axe injected
 * into and surfaces as `Execution context was destroyed`. Draining the network
 * FIRST puts that reload behind us, so the readiness wait resolves against the
 * document the scan will actually run on. The ~2s head poll leaves gaps far
 * wider than networkidle's 500ms, so it does not block the drain.
 */
async function awaitGraphReady(page: Page): Promise<void> {
  await page.goto(GRAPH_URL, { waitUntil: "load" });
  await page.waitForLoadState("networkidle");
  await page.waitForFunction(
    () => (window as unknown as CosmosWindow).__hyllaCosmos?.ready === true,
    undefined,
    { timeout: 60_000 },
  );
  await expect(page.locator('[role="alert"], [data-tone="error"]')).toHaveCount(0);
}

async function scan(page: Page, include?: string): Promise<Result[]> {
  const builder = new AxeBuilder({ page }).withTags([...WCAG_TAGS]);
  if (include !== undefined) builder.include(include);
  const { violations } = await builder.analyze();
  return violations;
}

/** One line per violating node — the readable form of the verdict. */
function render(violations: Result[]): string[] {
  return violations.flatMap((v) =>
    v.nodes.map((n: NodeResult) => `${v.impact ?? "unknown"} ${v.id} ${n.target.join(" ")}`),
  );
}

/**
 * THE assertion. Both the inventory and the firing control call THIS, so the
 * control proves the instrument the inventory rests on — a control that
 * exercised a different code path would prove nothing about it.
 */
function assertClean(violations: Result[], label: string): void {
  expect(render(violations), `${label}\n${JSON.stringify(violations, null, 2)}`).toEqual([]);
}

test.describe("accessibility floor", () => {
  /**
   * The welcome pane, which no scan reached before: the graph window is a place
   * you have to navigate to.
   *
   * SCOPED TO `home-pane`, AND THE SCOPE IS THE CLAIM. A whole-document scan of
   * the main window is red at every viewport on four pre-existing
   * `color-contrast` nodes this work does not own — the space switcher's
   * `max-w-36` label, the cwd breadcrumb's `text-muted-foreground/70`, a
   * sidebar's `text-xs text-muted-foreground`, and the harness's own "Saved API
   * keys could not be read" toast, which exists only because the browser cannot
   * reach the keychain. Asserting over them would make this gate fail for the
   * next person on something that was never theirs. The surrounding chrome is
   * owed its own scan and does not have one.
   *
   * Run at all three viewports, because the pane's button row and disclosure
   * re-lay-out across them.
   */
  test("the welcome pane has zero WCAG A/AA violations", async ({
    page,
  }, testInfo) => {
    await installTauriShellBridge(page, BACKEND, {});
    await page.goto("/", { waitUntil: "load" });
    await expect(page.getByRole("heading", { name: "Hylla", level: 1 })).toBeVisible();

    const violations = await scan(page, '[data-testid="home-pane"]');
    await testInfo.attach(`axe-first-screen-${testInfo.project.name}.json`, {
      body: JSON.stringify(violations, null, 2),
      contentType: "application/json",
    });
    assertClean(violations, `axe ${WCAG_TAGS.join(",")} on the welcome pane`);
  });

  test("graph window has zero WCAG A/AA violations", async ({ page }, testInfo) => {
    // MEASURED, not presumed: the artifact row's `text-muted-foreground` on its
    // own `bg-accent` active background reads 4.13:1 against the 4.5:1 floor, on
    // the row's counts and coverage spans. The row is not laid out at 375px, so
    // mobile is genuinely clean rather than merely unscanned.
    //
    // EXPECTED-FAIL, NOT SKIPPED: the scan still runs and still attaches its
    // findings, and Playwright turns the run RED the moment the token is fixed
    // and this passes. So the debt cannot be forgotten and this annotation
    // cannot outlive it — which a tolerated-violations baseline file could.
    test.fail(
      testInfo.project.name !== "mobile-375x667",
      "color-contrast 4.13:1 on the artifact row's muted text over bg-accent",
    );

    await awaitGraphReady(page);
    const violations = await scan(page);

    // Retained whatever the verdict: a red run's inventory is the artifact
    // worth having, and a green one's empty list is what a later regression is
    // read against.
    await testInfo.attach(`axe-${testInfo.project.name}.json`, {
      body: JSON.stringify(violations, null, 2),
      contentType: "application/json",
    });

    assertClean(violations, `axe ${WCAG_TAGS.join(",")} on ${GRAPH_URL}`);
  });

  /**
   * POSITIVE CONTROL ON THE SCANNER ITSELF.
   *
   * A scanner nobody has watched FAIL might be checking nothing — a rule aimed
   * at a surface it never reaches reports green forever. This strips one real
   * control's accessible name, watches the SAME assertion go red naming
   * `button-name`, restores it, and watches it go green again.
   *
   * The mutation is DOM-only and reverted in-page: touching the source tree
   * would make the control a thing someone has to remember to undo.
   */
  test("the scanner fires — stripped button name goes red, restore goes green", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "instrument control, not a rendering property — runs once",
    );

    await awaitGraphReady(page);

    const target = page.locator("button").first();
    await expect(target, "control needs a real button to strip").toBeVisible();

    const stripped = await page.evaluate(() => {
      const el = document.querySelector("button");
      if (!el) return null;
      const before = {
        label: el.getAttribute("aria-label"),
        title: el.getAttribute("title"),
        html: el.innerHTML,
      };
      el.removeAttribute("aria-label");
      el.removeAttribute("title");
      el.innerHTML = "";
      return before;
    });
    expect(stripped, "mutation found no button").not.toBeNull();

    const broken = await scan(page);
    // Names the RULE, not merely "something failed": a scan that went red for
    // an unrelated reason would satisfy a bare non-empty check.
    expect(
      broken.map((v) => v.id),
      `expected button-name, got:\n${render(broken).join("\n")}`,
    ).toContain("button-name");
    expect(() => assertClean(broken, "stripped")).toThrow();

    // The red this control produced, retained where a reader will see it: a
    // control whose failure is swallowed by toThrow() leaves nothing to read.
    await testInfo.attach("control-stripped-violations.txt", {
      body: render(broken).join("\n"),
      contentType: "text/plain",
    });
    console.log(`[a11y control] STRIPPED →\n${render(broken).join("\n")}`);

    await page.evaluate((before) => {
      const el = document.querySelector("button");
      if (!el || !before) return;
      el.innerHTML = before.html;
      if (before.label !== null) el.setAttribute("aria-label", before.label);
      if (before.title !== null) el.setAttribute("title", before.title);
    }, stripped);

    const restored = await scan(page);
    expect(
      restored.map((v) => v.id),
      `button-name survived the restore:\n${render(restored).join("\n")}`,
    ).not.toContain("button-name");
    console.log(`[a11y control] RESTORED → button-name absent from ${render(restored).length} node(s)`);
  });
});
