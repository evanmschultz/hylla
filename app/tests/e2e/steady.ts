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

/** How far inside `containerId`'s edges a box sits, per side, in CSS px. */
export interface Insets {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

/**
 * How far `testId`'s box sits inside `containerId`'s BORDER box, and the
 * padding the container declares on each side. Read from the page's own
 * layout, so a padding class that resolves to nothing reads as nothing.
 */
export async function insetsWithin(
  page: Page,
  testId: string,
  containerId: string,
): Promise<{ gap: Insets; padding: Insets }> {
  return page.evaluate(
    ([id, outerId]) => {
      const find = (name: string): Element => {
        const el = document.querySelector(`[data-testid="${name}"]`);
        if (el === null) throw new Error(`no element with test id "${name}"`);
        return el;
      };
      const inner = find(id).getBoundingClientRect();
      const outerEl = find(outerId);
      const outer = outerEl.getBoundingClientRect();
      if (inner.width === 0 || inner.height === 0)
        throw new Error(`"${id}" is not laid out`);
      const cs = getComputedStyle(outerEl);
      const px = (v: string) => Number.parseFloat(v) || 0;
      // Measured from inside the border: the border is the edge the eye sees.
      const border = {
        left: px(cs.borderLeftWidth),
        top: px(cs.borderTopWidth),
        right: px(cs.borderRightWidth),
        bottom: px(cs.borderBottomWidth),
      };
      return {
        gap: {
          left: inner.left - outer.left - border.left,
          top: inner.top - outer.top - border.top,
          right: outer.right - inner.right - border.right,
          bottom: outer.bottom - inner.bottom - border.bottom,
        },
        padding: {
          left: px(cs.paddingLeft),
          top: px(cs.paddingTop),
          right: px(cs.paddingRight),
          bottom: px(cs.paddingBottom),
        },
      };
    },
    [testId, containerId],
  );
}

/**
 * Fails unless `testId` lies inside `containerId`'s CONTENT box on each of
 * `sides`: no nearer an edge than the padding the container declares there,
 * and that padding is at least `least` px. A button drawn edge to edge in a
 * strip fails both ways: the strip declares no padding, and the gap is zero.
 */
export async function expectInsidePadding(
  page: Page,
  testId: string,
  containerId: string,
  sides: readonly (keyof Insets)[],
  least: number,
): Promise<void> {
  const { gap, padding } = await insetsWithin(page, testId, containerId);
  // Half a pixel: a zoomed page lays boxes out on fractions.
  const SLACK = 0.5;
  const wrong = sides
    .filter((s) => padding[s] < least || gap[s] < padding[s] - SLACK)
    .map((s) => `${s}: gap ${gap[s]}px, declared padding ${padding[s]}px`);
  expect(
    wrong,
    `${testId} reaches into ${containerId}'s padding, or it declares under ${least}px`,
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
