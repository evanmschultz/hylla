import { expect, type Page } from "@playwright/test";

/**
 * NOTHING MOVED: the check a screenshot cannot make. A key that jumps for two
 * frames under a finger, or a view that redraws a pixel lower on every
 * keystroke, ends where it began and looks right in any still picture.
 *
 * Every element is found by test id and measured with
 * `getBoundingClientRect()` on every animation frame while an action runs.
 * Only what every engine has: no layout-shift observer, which is Chromium's.
 */

/** A box as the page lays it out, in CSS px. */
export interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** How far one element strayed from where it stood when watching began. */
export interface Drift {
  testId: string;
  /** The largest change on any edge or size, in CSS px. */
  max: number;
  /** The frame, counted from the first one watched, that change was seen on. */
  frame: number;
  from: Box;
  to: Box;
}

type SteadyWindow = Window & {
  __steady?: { stop: () => Drift[] };
};

/** Frames watched after the action returns, so a late reflow is caught too. */
const AFTER_FRAMES = 12;

/**
 * Watches `testIds` every frame while `action` runs and for `AFTER_FRAMES`
 * after it, and returns each one's largest change. An element missing at the
 * start, or gone on any frame, fails here: something that vanished moved.
 */
export async function watchSteady(
  page: Page,
  testIds: readonly string[],
  action: () => Promise<void>,
): Promise<Drift[]> {
  await page.evaluate((ids) => {
    const boxOf = (id: string): Box => {
      const el = document.querySelector(`[data-testid="${id}"]`);
      if (el === null) throw new Error(`no element with test id "${id}"`);
      const r = el.getBoundingClientRect();
      return { x: r.x, y: r.y, width: r.width, height: r.height };
    };
    const drifts: Drift[] = ids.map((testId) => {
      const from = boxOf(testId);
      return { testId, max: 0, frame: 0, from, to: from };
    });
    let frame = 0;
    let failed: string | null = null;
    let handle = 0;
    const sample = () => {
      frame += 1;
      try {
        for (const d of drifts) {
          const now = boxOf(d.testId);
          const change = Math.max(
            Math.abs(now.x - d.from.x),
            Math.abs(now.y - d.from.y),
            Math.abs(now.width - d.from.width),
            Math.abs(now.height - d.from.height),
          );
          if (change > d.max) {
            d.max = change;
            d.frame = frame;
            d.to = now;
          }
        }
      } catch (e) {
        failed = String(e);
        return;
      }
      handle = requestAnimationFrame(sample);
    };
    handle = requestAnimationFrame(sample);
    (window as SteadyWindow).__steady = {
      stop: () => {
        cancelAnimationFrame(handle);
        if (failed !== null) throw new Error(`${failed} on frame ${frame}`);
        if (frame === 0) throw new Error("no frame was watched");
        return drifts;
      },
    };
  }, testIds);
  await action();
  await page.evaluate(async (frames) => {
    for (let i = 0; i < frames; i += 1) {
      await new Promise<void>((done) => requestAnimationFrame(() => done()));
    }
  }, AFTER_FRAMES);
  return page.evaluate(() => {
    const steady = (window as SteadyWindow).__steady;
    if (steady === undefined) throw new Error("nothing was being watched");
    delete (window as SteadyWindow).__steady;
    return steady.stop();
  });
}

/**
 * Fails when any of `testIds` moves or changes size by more than `tolerance`
 * CSS px while `action` runs, naming the element, the distance and the frame.
 */
export async function expectSteady(
  page: Page,
  testIds: readonly string[],
  action: () => Promise<void>,
  tolerance = 0,
): Promise<void> {
  const drifts = await watchSteady(page, testIds, action);
  const moved = drifts
    .filter((d) => d.max > tolerance)
    .map(
      (d) =>
        `${d.testId} moved ${d.max}px on frame ${d.frame}: ${JSON.stringify(d.from)} -> ${JSON.stringify(d.to)}`,
    );
  expect(moved, moved.join("\n")).toEqual([]);
}

async function boxOf(page: Page, testId: string): Promise<Box> {
  const box = await page.getByTestId(testId).boundingBox();
  if (box === null) throw new Error(`"${testId}" is not laid out`);
  return box;
}

/**
 * Fails unless all of `testId` lies inside `scrollerId`'s box: reachable
 * there without scrolling it.
 */
export async function expectInsideScroller(
  page: Page,
  testId: string,
  scrollerId: string,
): Promise<void> {
  const [inner, outer] = await Promise.all([
    boxOf(page, testId),
    boxOf(page, scrollerId),
  ]);
  const outside = {
    left: outer.x - inner.x,
    top: outer.y - inner.y,
    right: inner.x + inner.width - (outer.x + outer.width),
    bottom: inner.y + inner.height - (outer.y + outer.height),
  };
  const over = Object.entries(outside).filter(([, px]) => px > 0);
  expect(
    over,
    `${testId} is outside ${scrollerId}: ${JSON.stringify(outside)}`,
  ).toEqual([]);
}

/** Fails when the two boxes share any area. Touching edges do not overlap. */
export async function expectNoOverlap(
  page: Page,
  aId: string,
  bId: string,
): Promise<void> {
  const [a, b] = await Promise.all([boxOf(page, aId), boxOf(page, bId)]);
  const width = Math.min(a.x + a.width, b.x + b.width) - Math.max(a.x, b.x);
  const height = Math.min(a.y + a.height, b.y + b.height) - Math.max(a.y, b.y);
  const shared = width > 0 && height > 0 ? { width, height } : null;
  expect(
    shared,
    `${aId} ${JSON.stringify(a)} overlaps ${bId} ${JSON.stringify(b)}`,
  ).toBeNull();
}
