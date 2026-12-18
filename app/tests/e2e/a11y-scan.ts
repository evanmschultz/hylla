import Axe from "@axe-core/playwright";
import {
  expect,
  type Locator,
  type Page,
  type TestInfo,
} from "@playwright/test";
import type { AxeResults, NodeResult, Result } from "axe-core";
import { transitionsDone } from "./a11y-ipc";
import { pressTab } from "./focus-tab";
import { foldBarFaults } from "./fold-bars";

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

/**
 * THE axe builder every spec uses, and the only way into axe from a spec
 * (`tests/axe-chains.test.ts` holds that). It judges the page AT REST, as a
 * person reads it: a window fading in is drawn part-transparent over what is
 * behind it, so a scan inside the fade reports contrast the text never has.
 */
export class AxeBuilder extends Axe {
  readonly #page: Page;

  constructor(params: ConstructorParameters<typeof Axe>[0]) {
    super(params);
    this.#page = params.page;
  }

  override async analyze(): Promise<AxeResults> {
    await transitionsDone(this.#page);
    return super.analyze();
  }
}

export const WCAG_TAGS = ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"] as const;

/** WCAG 2.2's pointer-target floor. Absent from {@link WCAG_TAGS} — 2.2 only. */
export const TARGET_SIZE_RULE = "target-size";

/**
 * Every rule that decides whether a control ANNOUNCES itself — the half of
 * Rule Zero a screen reader depends on, and the half an icon-only button
 * silently fails. Rule Zero lives in the shared contributor rule "make every
 * surface accessible and seen".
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
 * The region a scan judges: a selector to include, or an include and an
 * exclude. An excluded region is judged by a scan of its own, never dropped.
 */
export type Scope = string | { include?: string; exclude?: string };

/**
 * WCAG 2.0–2.1 A/AA PLUS the 2.2 target-size floor — the broadest single
 * claim a scan here makes. Whole document unless `scope` names a region.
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
  scope?: Scope,
): Promise<{ violations: Result[]; unjudged: string[]; glyphOnly: string[] }> {
  const builder = new AxeBuilder({ page }).withTags([...WCAG_TAGS, "wcag22aa"]);
  const { include, exclude } =
    typeof scope === "string"
      ? { include: scope, exclude: undefined }
      : (scope ?? {});
  if (include !== undefined) builder.include(include);
  if (exclude !== undefined) builder.exclude(exclude);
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
 * The tallest viewport one scan uses. Past it the browser's surface limits
 * start to bite, so a taller page is scanned in slices.
 */
export const MAX_PASS = 16_000;

/** Slices overlap, so a line cut by a slice edge is whole in one of them. */
const SLICE_OVERLAP = 200;

type Scan = Awaited<ReturnType<typeof scanWithTargets>>;

async function twoFrames(page: Page): Promise<void> {
  // The resize or scroll handlers run, then the layout they cause.
  await page.evaluate(
    () =>
      new Promise<void>((done) =>
        requestAnimationFrame(() => requestAnimationFrame(() => done())),
      ),
  );
}

/**
 * Grows the viewport toward the page's full content height — the tallest
 * scrolling region included — so every node is on screen for the scan. Width
 * is kept: the layout under test is the one at this width. Returns the full
 * height; above {@link MAX_PASS} the viewport stops there, and
 * {@link scanRevealed} walks the rest in slices.
 */
export async function revealAll(page: Page): Promise<number> {
  const size = page.viewportSize();
  if (size === null) throw new Error("revealAll needs a fixed viewport");
  const height = await page.evaluate(() => {
    let tallest = document.documentElement.scrollHeight;
    for (const el of document.querySelectorAll<HTMLElement>("*")) {
      const overflow = getComputedStyle(el).overflowY;
      if (overflow !== "auto" && overflow !== "scroll") continue;
      if (el.scrollHeight <= el.clientHeight) continue;
      // A region nobody can see — in a closed <details>, say — is judged by
      // no one and would only inflate the page.
      if (!el.checkVisibility()) continue;
      const hidden = el.scrollHeight - el.clientHeight;
      tallest = Math.max(
        tallest,
        document.documentElement.clientHeight + hidden,
      );
    }
    return tallest;
  });
  await page.setViewportSize({
    width: size.width,
    height: Math.min(height, MAX_PASS),
  });
  await twoFrames(page);
  return height;
}

/**
 * Scrolls the document and every scrolling region to `top`, each clamped to
 * its own end. True while any of them still hides content below.
 */
async function scrollAllTo(page: Page, top: number): Promise<boolean> {
  const more = await page.evaluate((to) => {
    const scrollers = [
      document.scrollingElement,
      ...document.querySelectorAll<HTMLElement>("*"),
    ].filter((el): el is Element => {
      if (el === null || el.scrollHeight <= el.clientHeight) return false;
      if (el === document.scrollingElement) return true;
      if (!el.checkVisibility()) return false;
      const overflow = getComputedStyle(el).overflowY;
      return overflow === "auto" || overflow === "scroll";
    });
    let below = false;
    for (const el of scrollers) {
      el.scrollTop = Math.min(to, el.scrollHeight - el.clientHeight);
      if (to + el.clientHeight < el.scrollHeight) below = true;
    }
    return below;
  }, top);
  await twoFrames(page);
  return more;
}

/** One verdict from several slices of one page. */
function mergeSlices(slices: readonly Scan[]): Scan {
  const byRule = new Map<string, Result>();
  for (const v of slices.flatMap((s) => s.violations)) {
    const held = byRule.get(v.id);
    if (held === undefined) {
      byRule.set(v.id, { ...v, nodes: [...v.nodes] });
      continue;
    }
    const seen = new Set(held.nodes.map((n) => n.target.join(" ")));
    held.nodes.push(...v.nodes.filter((n) => !seen.has(n.target.join(" "))));
  }
  // Unjudged only if NO slice judged it: judged once is judged.
  const unjudged = slices
    .map((s) => s.unjudged)
    .reduce((kept, next) => {
      const there = new Set(next.map(targetOf));
      return kept.filter((l) => there.has(targetOf(l)));
    });
  return {
    violations: [...byRule.values()],
    unjudged,
    glyphOnly: [...new Set(slices.flatMap((s) => s.glyphOnly))],
  };
}

/**
 * {@link scanWithTargets} over the whole page: one pass when it fits
 * {@link MAX_PASS}, else one per slice, merged. `onSlice` runs with each slice
 * on screen, before it is scanned.
 */
export async function scanRevealed(
  page: Page,
  scope?: Scope,
  onSlice: (slice: number, of: number) => Promise<void> = async () => {},
): Promise<Scan> {
  const height = await revealAll(page);
  if (height <= MAX_PASS) {
    await onSlice(1, 1);
    return await scanWithTargets(page, scope);
  }
  const step = MAX_PASS - SLICE_OVERLAP;
  const of = Math.ceil((height - SLICE_OVERLAP) / step);
  const slices: Scan[] = [];
  for (let top = 0; ; top += step) {
    const more = await scrollAllTo(page, top);
    await onSlice(slices.length + 1, of);
    slices.push(await scanWithTargets(page, scope));
    if (!more) break;
    // A bound on the walk, not a silent cap: a page growing as it scrolls fails.
    if (slices.length > of) {
      throw new Error(`page kept growing past ${of} slices of ${step}px`);
    }
  }
  await scrollAllTo(page, 0);
  return mergeSlices(slices);
}

/**
 * A region that scrolls SIDEWAYS, such as the phone's tab strip, judged
 * across its whole width: a label cut by the strip's edge is one axe cannot
 * judge, so the strip is scrolled through in slices and the slices merged.
 */
export async function scanSideways(
  page: Page,
  selector: string,
  onSlice: (slice: number) => Promise<void> = async () => {},
): Promise<Scan> {
  const slices: Scan[] = [];
  for (let left = 0; ; ) {
    const at = await page.evaluate(
      ([sel, x]) => {
        const el = document.querySelector(sel);
        if (el === null) throw new Error(`${sel} is not in the page`);
        el.scrollLeft = x;
        return {
          width: el.clientWidth,
          more: x + el.clientWidth < el.scrollWidth,
        };
      },
      [selector, left] as const,
    );
    await twoFrames(page);
    await onSlice(slices.length + 1);
    slices.push(await scanWithTargets(page, selector));
    if (!at.more) break;
    // Half a strip per step: a label is whole in at least one slice.
    left += Math.max(1, Math.floor(at.width / 2));
    if (slices.length > 50) throw new Error(`${selector} never ended`);
  }
  return mergeSlices(slices);
}

/**
 * THE whole-surface verdict the settings, pairing and phone specs share: every
 * node on screen, a screenshot of exactly what was judged (Rule Zero — it
 * is read, not only kept), zero violations, and zero contrast left unjudged.
 */
export async function judgePage(
  page: Page,
  testInfo: TestInfo,
  name: string,
  scope?: Scope,
): Promise<void> {
  const scan = await scanRevealed(page, scope, async (slice, of) => {
    const shot = of === 1 ? name : `${name}-slice-${slice}-of-${of}`;
    await page.screenshot({ path: testInfo.outputPath(`${shot}.png`) });
  });
  await assertJudged(page, testInfo, name, scan, JSON.stringify(scope ?? ""));
  // Every fold bar the surface shows keeps its focus ring off its words, and
  // nothing it sits in cuts off its ring.
  expect(await page.evaluate(foldBarFaults), `fold bars on ${name}`).toEqual(
    [],
  );
}

/** {@link judgePage} for a region that scrolls sideways; see {@link scanSideways}. */
export async function judgeSideways(
  page: Page,
  testInfo: TestInfo,
  name: string,
  selector: string,
): Promise<void> {
  const scan = await scanSideways(page, selector, async (slice) => {
    await page.screenshot({
      path: testInfo.outputPath(`${name}-slice-${slice}.png`),
    });
  });
  await assertJudged(page, testInfo, name, scan, selector);
}

async function assertJudged(
  page: Page,
  testInfo: TestInfo,
  name: string,
  { violations, unjudged, glyphOnly }: Scan,
  region: string,
): Promise<void> {
  await testInfo.attach(`axe-${name}.json`, {
    body: JSON.stringify({ violations, unjudged, glyphOnly }, null, 2),
    contentType: "application/json",
  });
  assertClean(
    violations,
    `axe ${WCAG_TAGS.join(",")},wcag22aa on ${name} (${region})`,
  );
  const covers =
    unjudged.length === 0 ? [] : await coveredBy(page, unjudged.map(targetOf));
  expect(
    unjudged,
    `contrast axe could not judge on ${name}; drawn over them:\n${covers.join("\n")}`,
  ).toEqual([]);
}

/**
 * Hides everything behind a full-screen, OPAQUE modal for the scan, and
 * returns the undo. Axe counts a box under the modal that the text's box
 * sticks out of as "partially overlapping" and gives up on contrast, though
 * nothing under an opaque sheet can show through it. REFUSES a modal that is
 * translucent or leaves any of the screen uncovered: then what is behind DOES
 * show, and hiding it would hide a real contrast risk.
 */
export async function hideBehindOpaqueModal(
  page: Page,
  selector: string,
): Promise<() => Promise<void>> {
  const bg = await page.evaluate((sel) => {
    const modal = document.querySelector<HTMLElement>(sel);
    return modal === null ? null : getComputedStyle(modal).backgroundColor;
  }, selector);
  if (bg === null)
    throw new Error(`hideBehindOpaqueModal: ${selector} is not in the page`);
  // Read in Node with the parser the focus checks share: a Tailwind `/80`
  // computes to `oklab(… / 0.8)`, which a comma-only pattern reads as opaque.
  if (colourAlpha(bg) < 1) {
    throw new Error(
      `hideBehindOpaqueModal: ${selector} is translucent (${bg}): what is behind it shows`,
    );
  }
  const refusal = await page.evaluate((sel) => {
    const modal = document.querySelector<HTMLElement>(sel);
    if (modal === null) return `${sel} is not in the page`;
    const r = modal.getBoundingClientRect();
    if (
      r.left > 0 ||
      r.top > 0 ||
      r.right < window.innerWidth ||
      r.bottom < window.innerHeight
    ) {
      return `${sel} leaves part of the screen uncovered`;
    }
    for (let el: HTMLElement = modal; el.parentElement; el = el.parentElement) {
      for (const sibling of el.parentElement.children) {
        if (sibling === el || !(sibling instanceof HTMLElement)) continue;
        sibling.dataset.a11yHidden = "";
      }
    }
    // A rule, not inline styles: a descendant that sets its own visibility
    // (xterm does) would otherwise stay painted.
    const style = document.createElement("style");
    style.id = "a11y-hide-behind";
    style.textContent =
      "[data-a11y-hidden],[data-a11y-hidden] *{visibility:hidden!important}";
    document.head.append(style);
    return null;
  }, selector);
  if (refusal !== null) throw new Error(`hideBehindOpaqueModal: ${refusal}`);
  return async () => {
    await page.evaluate(() => {
      document.getElementById("a11y-hide-behind")?.remove();
      for (const el of document.querySelectorAll<HTMLElement>(
        "[data-a11y-hidden]",
      )) {
        delete el.dataset.a11yHidden;
      }
    });
  };
}

/** The selector an unjudged line starts with. */
function targetOf(line: string): string {
  return line.slice(0, line.indexOf(": "));
}

/**
 * For each node, what paints over its corners and middle: axe gives up on a
 * background when another element covers the text, and says only that.
 */
async function coveredBy(page: Page, selectors: string[]): Promise<string[]> {
  return await page.evaluate((sels) => {
    const describe = (el: Element) => {
      const r = el.getBoundingClientRect();
      const cls = [...el.classList].slice(0, 4).join(".");
      return `${el.tagName.toLowerCase()}${el.id ? `#${el.id}` : ""}${cls ? `.${cls}` : ""} @${Math.round(r.left)},${Math.round(r.top)} ${Math.round(r.width)}x${Math.round(r.height)}`;
    };
    return sels.map((sel) => {
      const el = document.querySelector(sel);
      if (el === null) return `${sel}: no longer in the page`;
      const r = el.getBoundingClientRect();
      const points = [
        [r.left + 1, r.top + 1],
        [r.right - 1, r.top + 1],
        [r.left + 1, r.bottom - 1],
        [r.right - 1, r.bottom - 1],
        [(r.left + r.right) / 2, (r.top + r.bottom) / 2],
      ];
      // Above it or under it: axe gives up either way when a box that is not
      // its own ancestor shares its pixels.
      const over = new Set<string>();
      for (const [x, y] of points) {
        for (const hit of document.elementsFromPoint(x, y)) {
          if (hit === el || el.contains(hit) || hit.contains(el)) continue;
          over.add(describe(hit));
        }
      }
      return `${describe(el)} <- ${[...over].join(" | ") || "nothing shares its pixels"}`;
    });
  }, selectors);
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
  // A ring that was on a moment ago fades out over its transition: read
  // mid-fade, it would be recorded as the element's rest.
  await transitionsDone(page);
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
    const lengths = [
      ...shadow.slice(colour[0].length).matchAll(/-?[\d.]+px/g),
    ].map((m) => Number.parseFloat(m[0]));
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
  // Rest is measured with nothing focused: a control holding focus from
  // before the walk would have its focus ring recorded as its rest, and
  // read as no indicator when the walk reaches it.
  await page.evaluate(() =>
    (document.activeElement as HTMLElement | null)?.blur?.(),
  );
  await snapshotRest(page);
  const refocused = await page.evaluate(() => {
    const el = document.activeElement;
    return el === null || el === document.body
      ? null
      : `${el.tagName.toLowerCase()} "${(el.textContent ?? "").trim().slice(0, 60)}"`;
  });
  if (refocused !== null) {
    throw new Error(
      `${refocused} took focus back before the walk, so its rest holds its ring`,
    );
  }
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
    await pressTab(page);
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
  await page.evaluate(() =>
    (document.activeElement as HTMLElement | null)?.blur(),
  );
  await page.mouse.move(0, 0);
  const png = await strip.screenshot({ animations: "disabled" });
  const boxes = await Promise.all(
    [strip, selected, unselected].map(async (l) => {
      const box = await l.boundingBox();
      if (box === null)
        throw new Error("selectionMark: an item is not laid out");
      return box;
    }),
  );
  return await page.evaluate(
    async ({ b64, boxes: [s, on, off] }) => {
      const bytes = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
      const bmp = await createImageBitmap(
        new Blob([bytes], { type: "image/png" }),
      );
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
      for (const p of offBand)
        counts.set(p.join(","), (counts.get(p.join(",")) ?? 0) + 1);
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
