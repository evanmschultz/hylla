import type { Page } from "@playwright/test";

/**
 * The ONE node picker for graph specs. Copies drifted apart, and a blind grid
 * sweep pays a throttled picker round trip per empty point, so on a slow frame
 * clock it outruns any test budget and its hit rate on few-pixel nodes depends
 * on layout. Every pick here starts from a point the renderer actually drew.
 */

/** Minimal read surface the picker needs off the narrow Cosmos dev seam. */
interface PickSeam {
  readonly hoveredNodeId: string | null;
  hasChildren(id: string): boolean;
  hasVisibleNeighbor(id: string): boolean;
  getVisiblePointCandidates(
    requirement: CandidateRequirement,
  ): readonly { id: string; x: number; y: number }[];
}

/** What a picked node must satisfy. */
export type CandidateRequirement = "connected" | "foldable";
type PickWindow = Window & { __hyllaCosmos?: PickSeam };

/** A pick: the node id plus the exact point that produced it. */
export interface SweepHit {
  readonly id: string;
  readonly sx: number;
  readonly sy: number;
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
 * hover picker, so the returned point is one a real mouse hover resolved.
 */
export async function pickCandidateNode(
  page: Page,
  requirement: CandidateRequirement,
): Promise<SweepHit | null> {
  const candidates = await page.evaluate(
    (needed) =>
      (
        window as unknown as PickWindow
      ).__hyllaCosmos?.getVisiblePointCandidates(needed) ?? [],
    requirement,
  );
  for (const target of candidates) {
    await page.mouse.move(target.x, target.y);
    await awaitHoverPick(page);
    const hovered = await page.evaluate(
      () =>
        (window as unknown as PickWindow).__hyllaCosmos?.hoveredNodeId ?? null,
    );
    if (hovered === null) continue;
    const matches = await page.evaluate(
      ({ id, needed }) => {
        const seam = (window as unknown as PickWindow).__hyllaCosmos;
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
