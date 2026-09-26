import { test, type Page } from "@playwright/test";

/**
 * The ONE grid hover sweep. Copies of it drifted apart and only the copy anyone
 * looked at got a budget, so it lives here and its budget is expressed as a
 * TYPE the caller cannot satisfy without granting one.
 */

/** Minimal read surface the sweep needs off the narrow Cosmos dev seam. */
interface SweepSeam {
  readonly hoveredNodeId: string | null;
  hasChildren(id: string): boolean;
  hasVisibleNeighbor(id: string): boolean;
  getVisiblePointCandidates(
    requirement: CandidateRequirement,
  ): readonly { id: string; x: number; y: number }[];
}

/** What a picked node must satisfy. */
export type CandidateRequirement = "connected" | "foldable";
type SweepWindow = Window & { __hyllaCosmos?: SweepSeam };

/** Screen rect the sweep walks, in Playwright page coordinates. */
export interface SweepBox {
  readonly x: number;
  readonly y: number;
  readonly width: number;
  readonly height: number;
}

/** A sweep hit: the node id plus the exact point that produced it. */
export interface SweepHit {
  readonly id: string;
  readonly sx: number;
  readonly sy: number;
}

/**
 * Added on top of whatever budget the test already carries. The sweep walks up
 * to 11x29 points, each a real mouse move plus a throttled picker round trip:
 * ~12s alone, inflating past Playwright's 30s default under parallel workers.
 * Expiry mid-sweep fails NO assertion and reports whichever line the clock
 * happened to reach, so an unbudgeted sweep misattributes its own cause.
 */
const SWEEP_ALLOWANCE_MS = 60_000;

const SWEEP_BUDGET = Symbol("hylla.hoverSweepBudget");

/**
 * Proof that {@link grantSweepBudget} ran. Unconstructible outside this module,
 * so `sweepForNode`'s signature is what forces the budget.
 */
export type SweepBudget = typeof SWEEP_BUDGET;

/**
 * Widens the running test's budget by the sweep's cost and returns the proof.
 * ADDITIVE, never absolute: a spec that already declared a larger budget keeps
 * it. A disabled budget (0) stays disabled rather than being capped here.
 */
export function grantSweepBudget(): SweepBudget {
  const current = test.info().timeout;
  if (current > 0) test.setTimeout(current + SWEEP_ALLOWANCE_MS);
  return SWEEP_BUDGET;
}

/** Cosmos throttles its GPU picker four frames; five binds an id to the point. */
export async function awaitHoverPick(page: Page): Promise<void> {
  await page.evaluate(async () => {
    for (let frame = 0; frame < 5; frame += 1) {
      await new Promise<void>((resolveFrame) =>
        requestAnimationFrame(() => resolveFrame()),
      );
    }
  });
}

/**
 * Walks the renderer's own drawn points and confirms one through Cosmos's real
 * hover picker. Preferred over {@link sweepForNode}: a blind grid pays a
 * throttled picker round trip per empty point, so on a slow frame clock it
 * outruns any budget, and its hit rate on few-pixel nodes depends on layout.
 */
export async function pickCandidateNode(
  page: Page,
  requirement: CandidateRequirement,
): Promise<SweepHit | null> {
  const candidates = await page.evaluate(
    (needed) =>
      (
        window as unknown as SweepWindow
      ).__hyllaCosmos?.getVisiblePointCandidates(needed) ?? [],
    requirement,
  );
  for (const target of candidates) {
    await page.mouse.move(target.x, target.y);
    await awaitHoverPick(page);
    const hovered = await page.evaluate(
      () =>
        (window as unknown as SweepWindow).__hyllaCosmos?.hoveredNodeId ?? null,
    );
    if (hovered === null) continue;
    const matches = await page.evaluate(
      ({ id, needed }) => {
        const seam = (window as unknown as SweepWindow).__hyllaCosmos;
        return needed === "foldable"
          ? (seam?.hasChildren(id) ?? false)
          : (seam?.hasVisibleNeighbor(id) ?? false);
      },
      { id: hovered, needed: requirement },
    );
    if (matches) return { id: hovered, sx: target.x, sy: target.y };
  }
  return null;
}

/**
 * Sweeps the real cursor across `box` until Cosmos's own picker reports a node,
 * optionally one with containment children. `budget` is the granted allowance:
 * `tsc` rejects a call that omits it, and the runtime check below catches the
 * same omission under Playwright, which transpiles specs WITHOUT type-checking.
 */
export async function sweepForNode(
  page: Page,
  box: SweepBox,
  budget: SweepBudget,
  needChildren = false,
): Promise<SweepHit | null> {
  if (budget !== SWEEP_BUDGET) {
    throw new Error(
      "sweepForNode called without grantSweepBudget(): the sweep outruns the " +
        "default test budget and would expire with no failing assertion",
    );
  }
  for (let gy = 0.25; gy <= 0.75; gy += 0.05) {
    for (let gx = 0.15; gx <= 0.85; gx += 0.025) {
      const sx = box.x + box.width * gx;
      const sy = box.y + box.height * gy;
      await page.mouse.move(sx, sy);
      await awaitHoverPick(page);
      const id = await page.evaluate(
        () =>
          (window as unknown as SweepWindow).__hyllaCosmos?.hoveredNodeId ??
          null,
      );
      if (!id) continue;
      if (needChildren) {
        const has = await page.evaluate(
          (nodeId) =>
            (window as unknown as SweepWindow).__hyllaCosmos?.hasChildren(
              nodeId,
            ) ?? false,
          id,
        );
        if (!has) continue;
      }
      return { id, sx, sy };
    }
  }
  return null;
}
