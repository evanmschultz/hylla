// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

const CSS = readFileSync(resolve(__dirname, "phoneInputs.css"), "utf8");

const FLOOR_OPEN = "@layer phone-floor {";

/** The body of the `phone-floor` block, braces matched. */
function floorBlock(css: string): { start: number; end: number; body: string } {
  const start = css.indexOf(FLOOR_OPEN);
  if (start < 0) return { start: -1, end: -1, body: "" };
  let depth = 0;
  for (let i = start + FLOOR_OPEN.length - 1; i < css.length; i++) {
    if (css[i] === "{") depth++;
    else if (css[i] === "}" && --depth === 0) {
      return {
        start,
        end: i + 1,
        body: css.slice(start + FLOOR_OPEN.length, i),
      };
    }
  }
  throw new Error("phone-floor block never closes");
}

/**
 * jsdom implements no cascade layers and drops a layer block, so the rules are
 * handed to it unwrapped; the layer itself is read from the source below.
 */
function unlayered(css: string): string {
  const { start, end, body } = floorBlock(css);
  return start < 0 ? css : css.slice(0, start) + body + css.slice(end);
}
/** The body of the first `@layer <name> {` block, braces matched; "" if none. */
function layerBlock(css: string, name: string): string {
  const open = `@layer ${name} {`;
  const start = css.indexOf(open);
  if (start < 0) return "";
  let depth = 0;
  for (let i = start + open.length - 1; i < css.length; i++) {
    if (css[i] === "{") depth++;
    else if (css[i] === "}" && --depth === 0)
      return css.slice(start + open.length, i);
  }
  throw new Error(`${name} layer block never closes`);
}

const MAIN = readFileSync(resolve(__dirname, "main.tsx"), "utf8");
const LAYERS = (() => {
  try {
    return readFileSync(resolve(__dirname, "phoneLayers.css"), "utf8");
  } catch {
    return "";
  }
})();

/** The floor's selector: an editor's scroller, but a card's file being read. */
const EDITABLE_SCROLLER =
  ".cm-editor:not([data-card-file-reading] .cm-editor) .cm-scroller";
const SCROLLER_FLOOR =
  /\.cm-editor:not\(\[data-card-file-reading\] \.cm-editor\) \.cm-scroller \{\s*font-size: max\(16px,[^;]*\) !important;/;

/** iOS WebKit zooms the page when a focused text field computes under 16px. */
const IOS_NO_ZOOM_PX = 16;

function px(el: Element): number {
  const v = getComputedStyle(el).fontSize;
  const m = /^max\(16px,\s*(.+)\)$/.exec(v);
  // jsdom keeps max() unevaluated; its floor is the first argument.
  if (m) return IOS_NO_ZOOM_PX;
  return Number.parseFloat(v);
}

function mountCase(html: string): Element {
  const host = document.createElement("div");
  // Small ambient font, as in the app's 11-13px chrome.
  host.style.fontSize = "11px";
  host.innerHTML = html;
  document.body.appendChild(host);
  const el = host.querySelector("[data-probe]");
  if (!el) throw new Error("probe missing");
  return el;
}

describe("phone: every focusable text field renders >= 16px", () => {
  let style: HTMLStyleElement;
  beforeEach(() => {
    style = document.createElement("style");
    style.textContent = unlayered(CSS);
    document.head.appendChild(style);
  });
  afterEach(() => {
    style.remove();
    document.body.innerHTML = "";
  });

  const cases: [string, string][] = [
    [
      "search/command input",
      '<input data-probe type="text" style="font-size:12px">',
    ],
    ["search input type", '<input data-probe type="search" class="text-xs">'],
    ["settings number input", '<input data-probe type="number">'],
    ["untyped input", "<input data-probe>"],
    ["textarea (composer, xterm helper)", "<textarea data-probe></textarea>"],
    ["select", "<select data-probe><option>a</option></select>"],
    [
      "CodeMirror content",
      '<div class="cm-editor"><div class="cm-scroller" style="font-size:13px"><div data-probe class="cm-content" contenteditable="true"></div></div></div>',
    ],
    ["plain contenteditable", '<div data-probe contenteditable="true"></div>'],
  ];

  for (const [name, html] of cases) {
    it(name, () => {
      expect(px(mountCase(html))).toBeGreaterThanOrEqual(IOS_NO_ZOOM_PX);
    });
  }

  // jsdom's cssstyle drops a max() that nests var(), so this one reads the
  // CSSOM declaration; the Simulator run is the computed-style proof.
  it("CodeMirror scroller floor keeps gutters aligned with content", () => {
    const rules = [...(style.sheet?.cssRules ?? [])] as CSSStyleRule[];
    const scroller = rules.find((r) => r.selectorText === EDITABLE_SCROLLER);
    expect(scroller?.style.getPropertyValue("font-size")).toMatch(
      /^max\(16px,/,
    );
    // CodeMirror injects its theme after this sheet at equal specificity.
    expect(CSS).toMatch(SCROLLER_FLOOR);
  });

  // A card's file opened to be read is no field: iOS zooms only for a field
  // that takes typing, so the floor would only stop the code drawing at the
  // size the settings give, and swallow the first third of a pinch.
  it("the scroller floor holds for every editor but a card's file being read", () => {
    const rules = [...(style.sheet?.cssRules ?? [])] as CSSStyleRule[];
    const floor = rules.find((r) => r.selectorText === EDITABLE_SCROLLER);
    if (floor === undefined) throw new Error("no scroller floor");
    const scroller = (around: string) =>
      mountCase(
        `<div ${around}><div class="cm-editor"><div data-probe class="cm-scroller"><div class="cm-content"></div></div></div></div>`,
      );
    expect(scroller("").matches(floor.selectorText)).toBe(true);
    expect(scroller("data-card-file-reading").matches(floor.selectorText)).toBe(
      false,
    );
  });

  // Tailwind keeps its utilities in cascade layers, and an !important in a
  // layer outranks every unlayered !important: the header search's
  // `text-[13px]!` did exactly that, and the page zoomed the moment the field
  // took focus. Among layers the FIRST declared wins for !important, so the
  // floor sits in a layer the phone entry declares before Tailwind's. jsdom
  // does not implement layers, so this reads the order; the Simulator run is
  // the computed-style proof.
  it("the floors sit in a layer declared before Tailwind's", () => {
    const imports = [...MAIN.matchAll(/^import "([^"]+\.css)";/gm)].map(
      (m) => m[1],
    );
    expect(imports[0]).toBe("./phoneLayers.css");
    expect(imports).toContain("../styles/globals.css");
    expect(LAYERS.replace(/\/\*[\s\S]*?\*\//g, "").trim()).toBe(
      "@layer phone-floor;",
    );
    const layered = floorBlock(CSS).body;
    expect(layered).toMatch(
      /textarea,\s*select,\s*\[contenteditable\]:not\(\[contenteditable="false"\]\) \{\s*font-size: max\(16px, 1em\) !important;/,
    );
    expect(layered).toMatch(SCROLLER_FLOOR);
  });

  it("control: without the phone sheet the same input computes under 16px", () => {
    style.remove();
    const el = mountCase(
      '<input data-probe type="text" style="font-size:12px">',
    );
    expect(px(el)).toBeLessThan(IOS_NO_ZOOM_PX);
  });

  it("never disables accessibility zoom", () => {
    expect(CSS).not.toMatch(/maximum-scale|user-scalable/);
    expect(MAIN).not.toMatch(/maximum-scale|user-scalable/);
  });

  // A zoomable page holds a tap while WebKit waits for a second one; the
  // first tap on a button can then be spent on that wait and never click.
  it("taps dispatch at once while pinch zoom stays on", () => {
    const html = document.documentElement;
    expect(getComputedStyle(html).touchAction).toBe("manipulation");
    expect(CSS).not.toMatch(/touch-action:\s*none/);
  });

  it("control: without the phone sheet taps keep the double-tap wait", () => {
    style.remove();
    expect(getComputedStyle(document.documentElement).touchAction).not.toBe(
      "manipulation",
    );
  });

  // WebKit resets touch-action at every element that scrolls, so the root's
  // value never reached the keys sheet's buttons and each tap there waited
  // for a second one. The control under the finger has to say it itself.
  // jsdom computes no WebKit "used" value; it shows what the button declares.
  const SCROLLED_BUTTON =
    '<div style="overflow-y:auto"><button data-probe>Control</button></div>';

  it("a button inside a scroller declares manipulation itself", () => {
    const base = layerBlock(CSS, "base");
    expect(base).toMatch(/\*\s*\{\s*touch-action:\s*manipulation;\s*\}/);
    const layered = document.createElement("style");
    layered.textContent = base;
    document.head.appendChild(layered);
    try {
      expect(getComputedStyle(mountCase(SCROLLED_BUTTON)).touchAction).toBe(
        "manipulation",
      );
    } finally {
      layered.remove();
    }
  });

  it("control: the root's value alone leaves that button without it", () => {
    expect(getComputedStyle(mountCase(SCROLLED_BUTTON)).touchAction).not.toBe(
      "manipulation",
    );
  });

  // Panels and dialogs portal out of the shell, so without these they keep
  // the full layout viewport and the keyboard covers their lower part.
  it("panels and dialogs end where the keyboard starts", () => {
    const rules = [...(style.sheet?.cssRules ?? [])] as CSSStyleRule[];
    const rule = (selector: string) =>
      // A layer block is a rule with no selector of its own.
      rules.find((r) => r.selectorText?.split(/,\s*/).includes(selector))
        ?.style;
    const side = rule('[data-slot="sheet-content"][data-side="right"]');
    expect(side?.getPropertyValue("height")).toBe("var(--vv-height, 100dvh)");
    expect(side?.getPropertyValue("top")).toBe("var(--vv-top, 0px)");
    expect(
      rule('[data-slot="sheet-content"][data-side="left"]')?.getPropertyValue(
        "height",
      ),
    ).toBe("var(--vv-height, 100dvh)");
    const bottom = rule('[data-slot="sheet-content"][data-side="bottom"]');
    expect(bottom?.getPropertyValue("bottom")).toBe("var(--vv-bottom, 0px)");
    // Clear of the status bar: a tall sheet's close sat under the battery.
    expect(
      (bottom?.getPropertyValue("max-height") ?? "").replace(/\s+/g, ""),
    ).toBe("calc(var(--vv-height,100dvh)-var(--safe-top,0px))");
    for (const dialog of [
      '[data-slot="dialog-content"]',
      '[data-slot="alert-dialog-content"]',
    ]) {
      const style = rule(dialog);
      expect(style?.getPropertyValue("max-height")).toBe("var(--dialog-room)");
      // jsdom drops the spaces inside a custom property's value.
      const flat = (name: string) =>
        (style?.getPropertyValue(name) ?? "").replace(/\s+/g, "");
      expect(flat("--dialog-room")).toContain("var(--vv-height,100dvh)");
      // Clear of the status bar: the viewer's title sat under the clock.
      expect(flat("--dialog-room")).toContain("-var(--safe-top,0px)");
      expect(flat("top")).toContain("+var(--safe-top,0px)");
    }
  });

  // Folded to its one line, the keys sheet is a strip the reader keeps while
  // using the screen; sat on the bottom edge it covered the tab bar.
  it("the folded keys sheet stands above the tab bar", () => {
    const rules = [...(style.sheet?.cssRules ?? [])] as CSSStyleRule[];
    const folded = rules.find((r) =>
      r.selectorText
        ?.split(/,\s*/)
        .includes(
          '[data-slot="sheet-content"][data-side="bottom"][data-terminal-keys-sheet][data-folded]',
        ),
    )?.style;
    const flat = (name: string) =>
      (folded?.getPropertyValue(name) ?? "").replace(/\s+/g, "");
    expect(flat("bottom")).toContain("var(--vv-bottom,0px)");
    expect(flat("bottom")).toContain("var(--phone-tab-bar-height,0px)");
  });

  // A height-only query also fires upright on a zoomed phone with the keyboard
  // up, where Send beside the box squeezes it to a sliver. jsdom evaluates no
  // container or media query, so this reads the nesting; the Playwright
  // upright cases are the layout proof.
  it("the side-by-side answer applies only with the screen sideways", () => {
    const code = CSS.replace(/\/\*[\s\S]*?\*\//g, "");
    expect(code).toMatch(
      /@media \(orientation: landscape\) \{\s*@container card-panel \(max-height: 260px\) \{/,
    );
    expect(
      code.match(/@container card-panel \(max-height: 260px\)/g),
    ).toHaveLength(1);
  });

  // The label line's list, shut, is still drawn until its close puts focus
  // back: neither typing nor an open list holds then, so every rule that
  // makes room for the list names that moment too, or its rows come back
  // for it and push the question and the box about.
  it("every rule kept while the label line's list is open is kept until its close is done", () => {
    const code = CSS.replace(/\/\*[\s\S]*?\*\//g, "");
    const OPEN = '[data-composer-to-summary] [aria-expanded="true"]';
    const SHOWN = "[data-composer-to-summary] [data-list-active]";
    const groups: string[] = [];
    for (let at = code.indexOf(":has("); at >= 0; ) {
      let depth = 0;
      let end = at + 4;
      for (; end < code.length; end++) {
        if (code[end] === "(") depth++;
        else if (code[end] === ")" && --depth === 0) break;
      }
      groups.push(code.slice(at, end + 1));
      at = code.indexOf(":has(", end);
    }
    const open = groups.filter((g) => g.includes(OPEN));
    expect(open.length).toBeGreaterThanOrEqual(8);
    expect(open.filter((g) => !g.includes(SHOWN))).toEqual([]);
    // The author's row is among them, in the short panel's block as well.
    const madeBy = code.match(/:has\([^{]*\)\s*\[data-card-made-by\]/g) ?? [];
    expect(madeBy).toHaveLength(2);
    for (const rule of madeBy) expect(rule).toContain(SHOWN);
  });

  it("is loaded only by the phone entry", () => {
    expect(MAIN).toMatch(/import "\.\/phoneInputs\.css";/);
  });
});
