// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

const CSS = readFileSync(resolve(__dirname, "phoneInputs.css"), "utf8");
const MAIN = readFileSync(resolve(__dirname, "main.tsx"), "utf8");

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
    style.textContent = CSS;
    document.head.appendChild(style);
  });
  afterEach(() => {
    style.remove();
    document.body.innerHTML = "";
  });

  const cases: [string, string][] = [
    ["search/command input", '<input data-probe type="text" style="font-size:12px">'],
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
    const scroller = rules.find(
      (r) => r.selectorText === ".cm-editor .cm-scroller",
    );
    expect(scroller?.style.getPropertyValue("font-size")).toMatch(
      /^max\(16px,/,
    );
    // CodeMirror injects its theme after this sheet at equal specificity.
    expect(CSS).toMatch(
      /\.cm-editor \.cm-scroller \{\s*font-size: max\(16px,[^;]*\) !important;/,
    );
  });

  it("control: without the phone sheet the same input computes under 16px", () => {
    style.remove();
    const el = mountCase('<input data-probe type="text" style="font-size:12px">');
    expect(px(el)).toBeLessThan(IOS_NO_ZOOM_PX);
  });

  it("never disables accessibility zoom", () => {
    expect(CSS).not.toMatch(/maximum-scale|user-scalable/);
    expect(MAIN).not.toMatch(/maximum-scale|user-scalable/);
  });

  it("is loaded only by the phone entry", () => {
    expect(MAIN).toMatch(/import "\.\/phoneInputs\.css";/);
  });
});
