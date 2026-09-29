import AxeBuilder from "@axe-core/playwright";
import {
  expect,
  type Locator,
  type Page,
  type TestInfo,
} from "@playwright/test";
import type { NodeResult, Result } from "axe-core";

/**
 * The one axe instrument every accessibility spec uses. Shared so that the
 * positive control in `a11y.spec.ts` proves the assertion the settings, pairing
 * and phone scans rest on too: a control that exercised a different code path
 * would prove nothing about them.
 *
 * `@axe-core/playwright` is pinned EXACT, not caretted: a rule ADDED in a minor
 * turns these gates red with no change of ours, so the version is a deliberate
 * input to the verdict rather than whatever resolved today.
 */

export const WCAG_TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"] as const;

/** WCAG 2.2's pointer-target floor. Absent from {@link WCAG_TAGS} — 2.2 only. */
export const TARGET_SIZE_RULE = "target-size";

/**
 * Every rule that decides whether a control ANNOUNCES itself — the half of
 * RULE ZERO §2 a screen reader depends on, and the half an icon-only button
 * silently fails.
 */
export const NAME_AND_ROLE_RULES = [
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

/** WCAG 2.0–2.1 A/AA, optionally narrowed to one region. */
export async function scan(page: Page, include?: string): Promise<Result[]> {
  const builder = new AxeBuilder({ page }).withTags([...WCAG_TAGS]);
  if (include !== undefined) builder.include(include);
  const { violations } = await builder.analyze();
  return violations;
}

/**
 * WCAG 2.0–2.1 A/AA PLUS the 2.2 target-size floor — the broadest single
 * claim a scan here makes. Whole document unless `include` names a region.
 *
 * `unjudged` is every node axe could NOT decide contrast for. Axe judges
 * contrast only for what is on screen, and reports the rest as incomplete
 * rather than failing it — so a long page scanned at one viewport is judged
 * above the fold and waved through below it. {@link revealAll} first, then
 * hold `unjudged` to empty.
 *
 * ONE reason is set apart rather than held: `nonBmp`, a node whose text is a
 * lone symbol glyph (ⓘ, ⌘). Axe never judges those at any viewport, so they
 * are listed in `glyphOnly` for the record and are NOT covered by this scan —
 * a named gap, not a pass.
 */
export async function scanWithTargets(
  page: Page,
  include?: string,
): Promise<{ violations: Result[]; unjudged: string[]; glyphOnly: string[] }> {
  const builder = new AxeBuilder({ page }).withTags([...WCAG_TAGS, "wcag22aa"]);
  if (include !== undefined) builder.include(include);
  const { violations, incomplete } = await builder.analyze();
  const nodes = incomplete
    .filter((r) => r.id === "color-contrast")
    .flatMap((r) => r.nodes);
  const line = (n: NodeResult) =>
    `${n.target.join(" ")}: ${n.any[0]?.message ?? "undecided"}`;
  const glyph = (n: NodeResult) =>
    (n.any[0]?.data as { messageKey?: string } | null)?.messageKey === "nonBmp";
  return {
    violations,
    unjudged: nodes.filter((n) => !glyph(n)).map(line),
    glyphOnly: nodes.filter(glyph).map(line),
  };
}

/**
 * Grows the viewport to the page's full content height — the tallest
 * scrolling region included — so every node is on screen for the scan.
 * Width is kept: the layout under test is the one at this width.
 */
export async function revealAll(page: Page): Promise<void> {
  const size = page.viewportSize();
  if (size === null) throw new Error("revealAll needs a fixed viewport");
  const height = await page.evaluate(() => {
    let tallest = document.documentElement.scrollHeight;
    for (const el of document.querySelectorAll<HTMLElement>("*")) {
      const overflow = getComputedStyle(el).overflowY;
      if (overflow !== "auto" && overflow !== "scroll") continue;
      if (el.scrollHeight <= el.clientHeight) continue;
      const hidden = el.scrollHeight - el.clientHeight;
      tallest = Math.max(
        tallest,
        document.documentElement.clientHeight + hidden,
      );
    }
    return tallest;
  });
  // A bound on the walk, not a silent cap: a taller page fails loudly here.
  if (height > 16_000) {
    throw new Error(`page is ${height}px tall — too tall to scan in one pass`);
  }
  await page.setViewportSize({ width: size.width, height });
  // Two frames: the resize handlers run, then the layout they cause.
  await page.evaluate(
    () =>
      new Promise<void>((done) =>
        requestAnimationFrame(() => requestAnimationFrame(() => done())),
      ),
  );
}

/**
 * THE whole-surface verdict the settings, pairing and phone specs share: every
 * node on screen, a screenshot of exactly what was judged (RULE ZERO §3 — it
 * is read, not only kept), zero violations, and zero contrast left unjudged.
 */
export async function judgePage(
  page: Page,
  testInfo: TestInfo,
  name: string,
  include?: string,
): Promise<void> {
  await revealAll(page);
  await page.screenshot({ path: testInfo.outputPath(`${name}.png`) });
  const { violations, unjudged, glyphOnly } = await scanWithTargets(
    page,
    include,
  );
  await testInfo.attach(`axe-${name}.json`, {
    body: JSON.stringify({ violations, unjudged, glyphOnly }, null, 2),
    contentType: "application/json",
  });
  assertClean(
    violations,
    `axe ${WCAG_TAGS.join(",")},wcag22aa on ${name}${include ? ` (${include})` : ""}`,
  );
  expect(unjudged, `contrast axe could not judge on ${name}`).toEqual([]);
}

/**
 * SCOPE BY RULE INSTEAD OF BY REGION: the claim narrows, and is then true of
 * the whole window.
 */
export async function scanRules(
  page: Page,
  rules: readonly string[],
): Promise<Result[]> {
  const { violations } = await new AxeBuilder({ page })
    .withRules([...rules])
    .analyze();
  return violations;
}

/** The computed styles a focus indicator is drawn with. */
export interface Ring {
  readonly outlineWidth: string;
  readonly outlineStyle: string;
  readonly outlineColor: string;
  readonly boxShadow: string;
}

export interface FocusState extends Ring {
  readonly order: string | null;
  readonly tag: string;
  readonly name: string;
  readonly focusVisible: boolean;
  /** The same element unfocused and unhovered; null when never snapshotted. */
  readonly rest: Ring | null;
}

/**
 * Records every element's ring styles with nothing hovered and nothing it
 * owns focused, so a focus state can be compared with its own rest. Call it
 * once the surface is drawn and before the first Tab.
 */
export async function snapshotRest(page: Page): Promise<void> {
  await page.mouse.move(0, 0);
  await page.evaluate(() => {
    const rest = new WeakMap<Element, Ring>();
    for (const el of document.querySelectorAll("*")) {
      const s = getComputedStyle(el);
      rest.set(el, {
        outlineWidth: s.outlineWidth,
        outlineStyle: s.outlineStyle,
        outlineColor: s.outlineColor,
        boxShadow: s.boxShadow,
      });
    }
    (window as unknown as { __a11yRest: WeakMap<Element, Ring> }).__a11yRest =
      rest;
  });
}

/**
 * What the browser says about whatever currently holds focus, once the
 * element's own transitions have settled: a ring that animates in reads as
 * zero width at its first frame, which would call a working indicator absent.
 */
export async function focusState(page: Page): Promise<FocusState | null> {
  return await page.evaluate(async () => {
    const el = document.activeElement as HTMLElement | null;
    if (!el || el === document.body) return null;
    await Promise.all(
      el
        .getAnimations()
        .filter((a) => a.effect?.getComputedTiming().iterations !== Infinity)
        .map((a) => a.finished.catch(() => undefined)),
    );
    const s = getComputedStyle(el);
    const rest =
      (
        window as unknown as { __a11yRest?: WeakMap<Element, Ring> }
      ).__a11yRest?.get(el) ?? null;
    return {
      order: el.getAttribute("data-a11y-order"),
      tag: el.tagName.toLowerCase(),
      name: (el.getAttribute("aria-label") ?? el.textContent ?? "")
        .trim()
        .slice(0, 60),
      focusVisible: el.matches(":focus-visible"),
      outlineWidth: s.outlineWidth,
      outlineStyle: s.outlineStyle,
      outlineColor: s.outlineColor,
      boxShadow: s.boxShadow,
      rest,
    };
  });
}

/** The alpha of a computed CSS colour; 0 for `transparent`. */
export function colourAlpha(colour: string): number {
  const c = colour.trim();
  if (c === "transparent") return 0;
  const slash = /\/\s*([\d.]+)(%?)\s*\)$/.exec(c);
  if (slash) return Number(slash[1]) / (slash[2] ? 100 : 1);
  const rgba = /^rgba\([^,]+,[^,]+,[^,]+,\s*([\d.]+)\s*\)$/.exec(c);
  if (rgba) return Number(rgba[1]);
  return 1;
}

/** Splits a computed list at its top-level commas. */
function topLevel(list: string): string[] {
  const out: string[] = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < list.length; i += 1) {
    if (list[i] === "(") depth += 1;
    else if (list[i] === ")") depth -= 1;
    else if (list[i] === "," && depth === 0) {
      out.push(list.slice(start, i).trim());
      start = i + 1;
    }
  }
  out.push(list.slice(start).trim());
  return out.filter((s) => s !== "");
}

/**
 * The shadows in a computed `box-shadow` that paint anything: a colour that
 * is not fully transparent AND some extent. Tailwind's idle ring stack and
 * `ring-0` compute to shadows of `0px 0px 0px 0px`, which paint nothing.
 */
export function paintedShadows(boxShadow: string): string[] {
  if (boxShadow === "none" || boxShadow === "") return [];
  return topLevel(boxShadow).filter((shadow) => {
    const colour = /^(?:[a-z-]+\([^)]*\)|#[0-9a-f]+|[a-z]+)/i.exec(shadow);
    if (colour === null || colourAlpha(colour[0]) === 0) return false;
    const lengths = [...shadow.slice(colour[0].length).matchAll(/-?[\d.]+px/g)]
      .map((m) => Number.parseFloat(m[0]));
    return lengths.some((n) => n !== 0);
  });
}

function paintedOutline(ring: Ring): string | null {
  const painted =
    ring.outlineStyle !== "none" &&
    Number.parseFloat(ring.outlineWidth) > 0 &&
    colourAlpha(ring.outlineColor) > 0;
  return painted
    ? `${ring.outlineStyle} ${ring.outlineWidth} ${ring.outlineColor}`
    : null;
}

/**
 * A focus indicator is an outline or a ring (Tailwind v4 compiles `ring-*` to
 * `box-shadow`) that PAINTS something, and paints something the element does
 * not already show at rest. A computed value that is merely not `none` proves
 * nothing: `ring-0` is a list of zero shadows. An element never snapshotted
 * has no rest to compare with, so it is not proven.
 */
export function hasVisibleIndicator(state: FocusState): boolean {
  if (state.rest === null) return false;
  const outline = paintedOutline(state);
  const outlineNew = outline !== null && outline !== paintedOutline(state.rest);
  const restShadows = new Set(paintedShadows(state.rest.boxShadow));
  const shadowNew = paintedShadows(state.boxShadow).some(
    (s) => !restShadows.has(s),
  );
  return outlineNew || shadowNew;
}

/**
 * Every Tab stop in the document, in order, reached by the Tab KEY alone from
 * the top: `:focus-visible` is a heuristic on how focus arrived, so a
 * programmatic `.focus()` could leave a broken indicator unrendered and green.
 *
 * Starts from a programmatic-only sentinel at the top of `<body>`: a bare
 * `blur()` leaves the browser's navigation starting point where focus was, so
 * the walk would begin mid-page and silently skip everything above it.
 *
 * Stops when focus comes back to the first stop or leaves the document, and
 * FAILS past `limit` — a walk that never cycles is a trap, not a pass.
 */
export async function tabStops(page: Page, limit = 120): Promise<FocusState[]> {
  await snapshotRest(page);
  await page.evaluate(() => {
    let i = 0;
    for (const el of document.querySelectorAll<HTMLElement>("*")) {
      el.setAttribute("data-a11y-order", String(i));
      i += 1;
    }
    const start = document.createElement("div");
    start.tabIndex = -1;
    start.id = "a11y-walk-start";
    document.body.prepend(start);
    start.focus();
  });
  const stops: FocusState[] = [];
  for (let i = 0; i < limit; i += 1) {
    await page.keyboard.press("Tab");
    if (i === 0) {
      await page.evaluate(() =>
        document.getElementById("a11y-walk-start")?.remove(),
      );
    }
    const state = await focusState(page);
    if (state === null) return stops;
    if (stops.length > 0 && state.order === stops[0].order) return stops;
    stops.push(state);
  }
  throw new Error(
    `Tab never cycled within ${limit} stops — a focus trap, or a page too long for this walk:\n${JSON.stringify(stops.map((s) => s.name))}`,
  );
}

export interface SelectionMark {
  /** Strongest contrast any pixel on the selected item's edge has with the strip. */
  readonly selected: number;
  /** The same, on an unselected item: the strip itself, so near 1. */
  readonly unselected: number;
  readonly strip: string;
}

/**
 * WCAG 1.4.11 for a selected item, read off the PAINTED pixels: axe checks
 * each label's own contrast and never whether "selected" is visible at all.
 *
 * Samples a band straddling the top edge of each item, across its middle, in
 * a screenshot of the strip — above the label, so text never counts. The
 * strip's colour is the commonest pixel on the unselected item's band.
 * Nothing hovered, nothing focused: a hover tint or focus ring is not the
 * selection mark.
 */
export async function selectionMark(
  page: Page,
  strip: Locator,
  selected: Locator,
  unselected: Locator,
): Promise<SelectionMark> {
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.mouse.move(0, 0);
  const png = await strip.screenshot({ animations: "disabled" });
  const boxes = await Promise.all(
    [strip, selected, unselected].map(async (l) => {
      const box = await l.boundingBox();
      if (box === null) throw new Error("selectionMark: an item is not laid out");
      return box;
    }),
  );
  return await page.evaluate(
    async ({ b64, boxes: [s, on, off] }) => {
      const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
      const bmp = await createImageBitmap(new Blob([bytes], { type: "image/png" }));
      const scale = bmp.width / s.width;
      const canvas = new OffscreenCanvas(bmp.width, bmp.height);
      const ctx = canvas.getContext("2d");
      if (ctx === null) throw new Error("selectionMark: no 2d context");
      ctx.drawImage(bmp, 0, 0);
      const data = ctx.getImageData(0, 0, bmp.width, bmp.height).data;
      const band = (b: { x: number; y: number; width: number }) => {
        const out: number[][] = [];
        const top = Math.round((b.y - s.y) * scale);
        const left = Math.round((b.x - s.x + b.width * 0.3) * scale);
        const right = Math.round((b.x - s.x + b.width * 0.7) * scale);
        const [y0, y1] = [top - 2 * scale, top + 3 * scale].map(Math.round);
        for (let y = y0; y <= y1; y += 1) {
          if (y < 0 || y >= bmp.height) continue;
          for (let x = left; x <= right; x += 1) {
            const i = (y * bmp.width + x) * 4;
            out.push([data[i], data[i + 1], data[i + 2]]);
          }
        }
        return out;
      };
      const lum = ([r, g, b]: number[]) => {
        const c = (v: number) => {
          const x = v / 255;
          return x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4;
        };
        return 0.2126 * c(r) + 0.7152 * c(g) + 0.0722 * c(b);
      };
      const ratio = (a: number[], b: number[]) => {
        const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x);
        return (hi + 0.05) / (lo + 0.05);
      };
      const offBand = band(off);
      const counts = new Map<string, number>();
      for (const p of offBand) counts.set(p.join(","), (counts.get(p.join(",")) ?? 0) + 1);
      const [top] = [...counts.entries()].sort((a, b) => b[1] - a[1]);
      if (top === undefined) throw new Error("selectionMark: empty band");
      const strip = top[0].split(",").map(Number);
      const strongest = (px: number[][]) =>
        Math.max(1, ...px.map((p) => ratio(p, strip)));
      return {
        selected: strongest(band(on)),
        unselected: strongest(offBand),
        strip: `rgb(${strip.join(",")})`,
      };
    },
    { b64: png.toString("base64"), boxes },
  );
}

/** One line per violating node — the readable form of the verdict. */
export function render(violations: Result[]): string[] {
  return violations.flatMap((v) =>
    v.nodes.map(
      (n: NodeResult) =>
        `${v.impact ?? "unknown"} ${v.id} ${n.target.join(" ")}`,
    ),
  );
}

/**
 * THE assertion. The inventories and the firing control all call THIS, so the
 * control proves the instrument every inventory rests on.
 */
export function assertClean(violations: Result[], label: string): void {
  expect(
    render(violations),
    `${label}\n${JSON.stringify(violations, null, 2)}`,
  ).toEqual([]);
}
