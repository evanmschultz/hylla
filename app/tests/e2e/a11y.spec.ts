import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";
import type { NodeResult, Result } from "axe-core";

import {
  GRAPH_ROUTES,
  installTauriShellBridge,
  KANBAN_ROUTES,
} from "./tauri-shell-bridge";

/**
 * Automated accessibility floor (RULE ZERO §2), run against the LIVE devserver
 * on the app window at `/` and on the standalone graph route `/graph.html`,
 * which only the dev server serves.
 *
 * EVERY TEST HERE STATES ITS SCOPE, and the scope is the claim. Two kinds are
 * used, and the difference matters: a REGION scope (the welcome pane) narrows
 * the surface, while a RULE scope (names and roles) narrows the property and
 * holds for the whole window. Neither is a whole-window zero, because no
 * honest one exists across every rule yet.
 *
 * SCOPE IS PINNED to the seeded fixture: `useGraphData` otherwise takes the
 * LARGEST artifact by node_count, and the corpus is shared and mutable, so an
 * unpinned scan silently changes page as other specs ingest.
 *
 * WHAT AXE CANNOT SEE IS COVERED SEPARATELY HERE: Tab reachability, focus
 * ORDER and the rendered focus indicator are live browser behaviour, not
 * markup, so they are driven by real key presses. `target-size` is WCAG 2.2
 * and is invisible to {@link WCAG_TAGS}, so it is named as a rule.
 *
 * STILL NOT COVERED, and not claimed: the dyslexia metrics RULE ZERO §1 is
 * actually about — line length, line height, weight, progressive disclosure —
 * and the Cosmos canvas, which is ONE opaque node to axe. A green run here
 * means "no broken markup and a working keyboard path", never "usable
 * non-visually".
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
  await expect(page.locator('[role="alert"], [data-tone="error"]')).toHaveCount(
    0,
  );
}

/** The main window on its first screen, with the shell bridge installed. */
async function openHome(page: Page): Promise<void> {
  await installTauriShellBridge(page, BACKEND, {});
  await page.goto("/", { waitUntil: "load" });
  await expect(
    page.getByRole("heading", { name: "Hylla", level: 1 }),
  ).toBeVisible();
}

async function scan(page: Page, include?: string): Promise<Result[]> {
  const builder = new AxeBuilder({ page }).withTags([...WCAG_TAGS]);
  if (include !== undefined) builder.include(include);
  const { violations } = await builder.analyze();
  return violations;
}

/**
 * SCOPE BY RULE INSTEAD OF BY REGION.
 *
 * A region scope buys a passing gate by shrinking the surface; a rule scope
 * buys one by narrowing the CLAIM, and the claim is then true of the WHOLE
 * window. Names and roles are clean app-wide where contrast is not, so the
 * broad statement is available here and nowhere else in this file.
 */
async function scanRules(
  page: Page,
  rules: readonly string[],
): Promise<Result[]> {
  const { violations } = await new AxeBuilder({ page })
    .withRules([...rules])
    .analyze();
  return violations;
}

/**
 * Every rule that decides whether a control ANNOUNCES itself — the half of
 * RULE ZERO §2 a screen reader depends on, and the half an icon-only button
 * silently fails.
 */
const NAME_AND_ROLE_RULES = [
  "button-name",
  "link-name",
  "aria-command-name",
  "aria-toggle-field-name",
  "input-button-name",
  "image-alt",
  "input-image-alt",
  "select-name",
  "aria-input-field-name",
  "label",
  "frame-title",
  "aria-roles",
  "aria-valid-attr-value",
  "aria-required-attr",
] as const;

/** WCAG 2.2's pointer-target floor. Absent from {@link WCAG_TAGS} — 2.2 only. */
const TARGET_SIZE_RULE = "target-size";

const HOME_PANE = '[data-testid="home-pane"]';

/**
 * The main window's MEASURED contrast debt, per viewport. EMPTY at every
 * viewport, which is a result and not an assumption — the three nodes this
 * scan found (`.max-w-36` 3.82:1, `.text-muted-foreground\/70` 2.68:1, `kbd`
 * 4.13:1) were all one root cause and are fixed in the token and the two call
 * sites.
 *
 * KEPT AS A LIST rather than collapsed to `toEqual([])`, because the shape is
 * the point: debt SHRINKS here. An entry added without a measurement beside it
 * is someone converting a regression into a baseline.
 */
const KNOWN_CONTRAST_DEBT: Readonly<Record<string, readonly string[]>> = {
  "mobile-375x667": [],
  "tablet-768x1024": [],
  "desktop-1280x800": [],
};

/**
 * Focusable by the SAME definition the browser uses for Tab, minus the
 * programmatic-only `tabindex="-1"`.
 */
const FOCUSABLE =
  'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

interface FocusState {
  readonly order: string | null;
  readonly tag: string;
  readonly name: string;
  readonly focusVisible: boolean;
  readonly outlineWidth: string;
  readonly outlineStyle: string;
  readonly boxShadow: string;
}

/**
 * Stamps the pane's focusable children with their DOM index and returns the
 * count, so a later Tab stop can be identified by POSITION rather than by a
 * selector that two controls could share.
 */
async function stampFocusOrder(page: Page): Promise<number> {
  return await page.evaluate(
    ({ pane, focusable }) => {
      const root = document.querySelector(pane);
      if (!root) return 0;
      const els = Array.from(root.querySelectorAll<HTMLElement>(focusable));
      for (const [i, el] of els.entries()) {
        el.setAttribute("data-a11y-order", String(i));
      }
      return els.length;
    },
    { pane: HOME_PANE, focusable: FOCUSABLE },
  );
}

/** Tabs from wherever focus is until it lands inside the pane. Bounded. */
async function tabIntoPane(page: Page): Promise<boolean> {
  for (let i = 0; i < 80; i += 1) {
    await page.keyboard.press("Tab");
    const inPane = await page.evaluate(
      (pane) => document.activeElement?.closest(pane) != null,
      HOME_PANE,
    );
    if (inPane) return true;
  }
  return false;
}

/** What the browser says about whatever currently holds focus. */
async function focusState(page: Page): Promise<FocusState | null> {
  return await page.evaluate(() => {
    const el = document.activeElement as HTMLElement | null;
    if (!el || el === document.body) return null;
    const s = getComputedStyle(el);
    return {
      order: el.getAttribute("data-a11y-order"),
      tag: el.tagName.toLowerCase(),
      name: (el.getAttribute("aria-label") ?? el.textContent ?? "")
        .trim()
        .slice(0, 60),
      focusVisible: el.matches(":focus-visible"),
      outlineWidth: s.outlineWidth,
      outlineStyle: s.outlineStyle,
      boxShadow: s.boxShadow,
    };
  });
}

/**
 * A focus ring is EITHER an outline or a ring — Tailwind v4 compiles `ring-*`
 * to `box-shadow`, so checking only `outline` would call the shipped Button's
 * real indicator missing.
 */
function hasVisibleIndicator(state: FocusState): boolean {
  const outlined =
    state.outlineStyle !== "none" && Number.parseFloat(state.outlineWidth) > 0;
  return outlined || (state.boxShadow !== "none" && state.boxShadow !== "");
}

/** One line per violating node — the readable form of the verdict. */
function render(violations: Result[]): string[] {
  return violations.flatMap((v) =>
    v.nodes.map(
      (n: NodeResult) =>
        `${v.impact ?? "unknown"} ${v.id} ${n.target.join(" ")}`,
    ),
  );
}

/**
 * THE assertion. Both the inventory and the firing control call THIS, so the
 * control proves the instrument the inventory rests on — a control that
 * exercised a different code path would prove nothing about it.
 */
function assertClean(violations: Result[], label: string): void {
  expect(
    render(violations),
    `${label}\n${JSON.stringify(violations, null, 2)}`,
  ).toEqual([]);
}

test.describe("accessibility floor", () => {
  /**
   * The 30s default cannot hold these: an axe pass over the whole graph window
   * runs the full rule set against every node in the document, and the FIRST
   * `goto` of a run pays Vite's cold dependency optimization.
   *
   * MEASURED, not padded — and it is why `awaitGraphReady`'s own 60s
   * `waitForFunction` was unreachable before: an inner wait longer than the
   * test budget can never fire, so the test died on the outer clock reporting
   * the wrong thing.
   */
  test.describe.configure({ timeout: 180_000 });

  /**
   * The welcome pane, which no scan reached before: the graph window is a place
   * you have to navigate to.
   *
   * SCOPED TO `home-pane`, AND THE SCOPE IS THE CLAIM: this says nothing about
   * the surrounding chrome, which the rule-scoped tests below cover instead.
   *
   * Run at all three viewports, because the pane's button row and disclosure
   * re-lay-out across them.
   */
  test("the welcome pane has zero WCAG A/AA violations", async ({
    page,
  }, testInfo) => {
    await openHome(page);

    const violations = await scan(page, HOME_PANE);
    await testInfo.attach(`axe-first-screen-${testInfo.project.name}.json`, {
      body: JSON.stringify(violations, null, 2),
      contentType: "application/json",
    });
    assertClean(violations, `axe ${WCAG_TAGS.join(",")} on the welcome pane`);
  });

  /**
   * THE BROADEST CLAIM IN THIS FILE, and the only whole-window one that passes:
   * every control in the main window announces itself.
   *
   * Scoped by RULE, not by region (see {@link scanRules}). That is what makes
   * it both honest and wide — it says nothing about contrast, which is red
   * app-wide, and everything about names and roles, which are not.
   *
   * This is the check the icon-only top-bar controls were owed. They pass:
   * `Header.tsx` and `SidebarRail.tsx` set `aria-label` on theirs.
   */
  test("every control in the main window has an accessible name and valid role", async ({
    page,
  }, testInfo) => {
    await openHome(page);

    const violations = await scanRules(page, NAME_AND_ROLE_RULES);
    await testInfo.attach(`axe-names-${testInfo.project.name}.json`, {
      body: JSON.stringify(violations, null, 2),
      contentType: "application/json",
    });
    assertClean(
      violations,
      `axe ${NAME_AND_ROLE_RULES.join(",")} on the main window`,
    );
  });

  /**
   * WHOLE-WINDOW CONTRAST, against the pinned inventory in
   * {@link KNOWN_CONTRAST_DEBT} — empty, so this currently asserts zero.
   *
   * Written as a ratchet rather than `toEqual([])` so that the day someone
   * cannot fix a violation, the honest move (pin it WITH its measurement) is
   * available and visible, instead of the dishonest one: deleting the test or
   * shrinking its scope until it passes.
   */
  test("main-window contrast debt matches the pinned inventory exactly", async ({
    page,
  }, testInfo) => {
    await openHome(page);

    // Toasts are excluded because they RACE: a toast fading in or out lands in
    // the scan at some viewports and not others, and axe reads its partial
    // opacity as low contrast. A gate that answers differently per run teaches
    // the next person to re-run until green. Toast colours are pinned
    // deterministically instead: the Toaster draws descriptions in the theme's
    // muted text (`src/components/ui/sonner.test.tsx`), and every shipped
    // theme's muted text is AA-tested (`themes/contrast.test.ts`).
    // `openHome` raises no toast: its shell bridge answers the keyring read.
    const { violations } = await new AxeBuilder({ page })
      .withRules(["color-contrast"])
      .exclude("[data-sonner-toaster]")
      .analyze();

    const found = violations
      .flatMap((v) => v.nodes.map((n: NodeResult) => n.target.join(" ")))
      .sort();

    // RULE ZERO §3: a contrast verdict nobody looked at is a number, not a
    // judgement. Written to a real path rather than only attached, so it can
    // be opened without unpacking a trace.
    await page.screenshot({ path: testInfo.outputPath("main-window.png") });

    await testInfo.attach(`contrast-inventory-${testInfo.project.name}.json`, {
      body: JSON.stringify({ found, violations }, null, 2),
      contentType: "application/json",
    });
    console.log(
      `[a11y contrast ${testInfo.project.name}] ${found.length}:\n${found.join("\n")}`,
    );

    const pinned = [
      ...(KNOWN_CONTRAST_DEBT[testInfo.project.name] ?? []),
    ].sort();
    expect(
      found,
      `contrast debt changed — shrink the pinned list, or fix the new one:\n${JSON.stringify(violations, null, 2)}`,
    ).toEqual(pinned);
  });

  /**
   * WCAG 2.2 pointer targets, which {@link WCAG_TAGS} cannot reach — the tag
   * set stops at 2.1, so `target-size` runs for nobody until it is named.
   *
   * Pane-scoped: the surrounding chrome packs icon controls tighter than 24px
   * and is owed its own pass (inventory below).
   */
  test("the welcome pane meets the WCAG 2.2 target-size floor", async ({
    page,
  }, testInfo) => {
    await openHome(page);

    const { violations } = await new AxeBuilder({ page })
      .withRules([TARGET_SIZE_RULE])
      .include(HOME_PANE)
      .analyze();

    await testInfo.attach(`axe-target-size-${testInfo.project.name}.json`, {
      body: JSON.stringify(violations, null, 2),
      contentType: "application/json",
    });
    assertClean(violations, `axe ${TARGET_SIZE_RULE} on the welcome pane`);
  });

  /**
   * KEYBOARD REACHABILITY AND FOCUS ORDER, which axe cannot see at all: it
   * reads markup, and Tab order is a live browser behaviour.
   *
   * Tabs from the TOP OF THE DOCUMENT rather than focusing a control directly,
   * because "reachable" is the claim — a control you can only reach by calling
   * `.focus()` is reachable by no user.
   */
  test("the welcome pane is reachable and correctly ordered by Tab alone", async ({
    page,
  }) => {
    await openHome(page);

    const expected = await stampFocusOrder(page);
    expect(
      expected,
      "welcome pane exposes no focusable control",
    ).toBeGreaterThan(0);

    const reached = await tabIntoPane(page);
    expect(reached, `Tab never reached ${HOME_PANE}`).toBe(true);

    const first = await focusState(page);
    expect(
      first?.order,
      "the pane's first Tab stop is not its first control",
    ).toBe("0");

    const seen = [first];
    for (let i = 1; i < expected; i += 1) {
      await page.keyboard.press("Tab");
      seen.push(await focusState(page));
    }

    expect(
      seen.map((s) => s?.order),
      `focus order diverged from DOM order:\n${JSON.stringify(seen, null, 2)}`,
    ).toEqual(Array.from({ length: expected }, (_, i) => String(i)));
  });

  /**
   * VISIBLE FOCUS, asserted on the shipped component defaults rather than on
   * this screen — RULE ZERO §2 puts the fix in the component so no screen
   * re-decides it, and `button.tsx`'s base carries `focus-visible:ring-3`.
   *
   * Focus arrives by TAB, never `.focus()`: `:focus-visible` is a heuristic on
   * HOW focus was given, so a programmatic focus can leave the real indicator
   * unrendered and this check green on a broken default.
   */
  test("every welcome-pane control shows a focus indicator when tabbed to", async ({
    page,
  }, testInfo) => {
    await openHome(page);

    const total = await stampFocusOrder(page);
    expect(total).toBeGreaterThan(0);
    expect(await tabIntoPane(page), `Tab never reached ${HOME_PANE}`).toBe(
      true,
    );

    const states: FocusState[] = [];
    for (let i = 0; i < total; i += 1) {
      const state = await focusState(page);
      expect(state, `no element focused at pane stop ${i}`).not.toBeNull();
      if (state) states.push(state);
      if (i < total - 1) await page.keyboard.press("Tab");
    }

    await testInfo.attach(`focus-indicators-${testInfo.project.name}.json`, {
      body: JSON.stringify(states, null, 2),
      contentType: "application/json",
    });

    const unindicated = states.filter(
      (s) => !s.focusVisible || !hasVisibleIndicator(s),
    );
    expect(
      unindicated,
      `controls with no visible focus indicator:\n${JSON.stringify(unindicated, null, 2)}`,
    ).toEqual([]);
  });

  /**
   * The board and the graph as a person meets them: regions of the main
   * window, opened from the palette. Scoped to the surface, and the scope is
   * the claim; the chrome around it is covered by the rule-scoped tests above.
   */
  for (const feature of [
    { kind: "kanban", command: "Open the board", routes: KANBAN_ROUTES },
    { kind: "graph", command: "Open the graph", routes: GRAPH_ROUTES },
  ] as const) {
    test(`the in-app ${feature.kind} has zero WCAG A/AA violations`, async ({
      page,
    }, testInfo) => {
      await installTauriShellBridge(page, BACKEND, feature.routes);
      // The same pinned scope as GRAPH_URL; the shell ignores the params.
      await page.goto(`/${new URL(GRAPH_URL, "http://x").search}`, {
        waitUntil: "load",
      });
      await page.waitForLoadState("networkidle");
      // A narrow window keeps the palette one menu away, under More.
      const palette = page.getByRole("button", { name: "Command palette" });
      const more = page.getByRole("button", { name: "More", exact: true });
      await expect(palette.or(more).first()).toBeVisible();
      if (await palette.isVisible()) await palette.click();
      else {
        await more.click();
        await page.getByRole("menuitem", { name: /Command palette/ }).click();
      }
      await page.getByPlaceholder("Type a command").fill(feature.command);
      await page
        .getByRole("option", { name: feature.command, exact: true })
        .click();

      const surface = `[data-feature-surface="${feature.kind}"]`;
      if (feature.kind === "graph") {
        await page.waitForFunction(
          () =>
            (window as unknown as CosmosWindow).__hyllaCosmos?.ready === true,
          undefined,
          { timeout: 60_000 },
        );
      } else {
        await expect(
          page
            .locator(surface)
            .getByTestId("kanban-board")
            .or(page.locator(surface).getByTestId("kanban-empty")),
        ).toBeVisible({ timeout: 60_000 });
      }
      await expect(
        page.locator('[role="alert"], [data-tone="error"]'),
      ).toHaveCount(0);

      await page.screenshot({
        path: testInfo.outputPath(`in-app-${feature.kind}.png`),
      });
      const violations = await scan(page, surface);
      await testInfo.attach(
        `axe-in-app-${feature.kind}-${testInfo.project.name}.json`,
        {
          body: JSON.stringify(violations, null, 2),
          contentType: "application/json",
        },
      );
      assertClean(violations, `axe ${WCAG_TAGS.join(",")} on ${surface}`);

      const names = await scanRules(page, NAME_AND_ROLE_RULES);
      assertClean(
        names,
        `axe ${NAME_AND_ROLE_RULES.join(",")} on the main window with the ${feature.kind} open`,
      );
    });
  }

  test("graph window has zero WCAG A/AA violations", async ({
    page,
  }, testInfo) => {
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
    console.log(
      `[a11y control] RESTORED → button-name absent from ${render(restored).length} node(s)`,
    );
  });
});
