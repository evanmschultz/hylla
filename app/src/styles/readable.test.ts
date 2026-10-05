// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";

const GLOBALS = readFileSync(resolve(__dirname, "globals.css"), "utf8");
const PHONE = readFileSync(
  resolve(__dirname, "../mobile/phoneSelect.css"),
  "utf8",
);

/** `globals.css` from its page-wide selection rule to the field rule after it. */
function selectionRules(): string {
  const from = GLOBALS.indexOf("body {\n  -webkit-user-select: none;");
  const to = GLOBALS.indexOf("}", GLOBALS.indexOf(".select-text *", from));
  if (from < 0 || to < 0) throw new Error("selection rules not found");
  return GLOBALS.slice(from, to + 1);
}

let sheets: HTMLStyleElement[] = [];
function load(...css: string[]): void {
  sheets = css.map((text) => {
    const style = document.createElement("style");
    style.textContent = text;
    document.head.appendChild(style);
    return style;
  });
}

function mount(html: string): Element {
  document.body.innerHTML = html;
  const el = document.querySelector("[data-probe]");
  if (!el) throw new Error("probe missing");
  return el;
}

/** `auto` takes the parent's answer; jsdom leaves that to the reader. */
function effective(el: Element | null): string {
  for (let at = el; at !== null; at = at.parentElement) {
    const v = getComputedStyle(at).getPropertyValue("user-select");
    if (v !== "" && v !== "auto") return v;
  }
  return "text";
}

afterEach(() => {
  for (const s of sheets) s.remove();
  sheets = [];
  document.body.innerHTML = "";
});

const READ: [string, string][] = [
  [
    "a card's body text",
    "<div data-readable><div><span data-probe>x</span></div></div>",
  ],
  ["a paragraph", "<div data-readable><p data-probe>x</p></div>"],
  [
    "a field in a label",
    "<div data-readable><label><textarea data-probe></textarea></label></div>",
  ],
  [
    "an opt-in in a button",
    '<div data-readable><button><code class="select-text" data-probe>x</code></button></div>',
  ],
];
const PRESSED: [string, string][] = [
  ["a button", "<div data-readable><button data-probe>Send</button></div>"],
  [
    "a paragraph in a button",
    "<div data-readable><button><p data-probe>Open</p></button></div>",
  ],
  [
    "a disclosure",
    "<div data-readable><details><summary data-probe>More</summary></details></div>",
  ],
  [
    "a grip",
    '<div data-readable><div role="separator" data-probe></div></div>',
  ],
  ["text outside a readable region", "<div><p data-probe>x</p></div>"],
];

describe("desktop: a readable region's text selects, its controls do not", () => {
  it.each(READ)("%s selects", (_n, html) => {
    load(selectionRules());
    expect(effective(mount(html))).toBe("text");
  });
  it.each(PRESSED)("%s does not", (_n, html) => {
    load(selectionRules());
    expect(effective(mount(html))).toBe("none");
  });
});

describe("phone: the readable rules change nothing the phone sheet decides", () => {
  const CASES: string[] = [
    ...READ.map(([, h]) => h),
    ...PRESSED.slice(0, -1).map(([, h]) => h),
    "<div data-readable><nav><span data-probe>Board</span></nav></div>",
    '<div data-readable><div class="xterm"><span data-probe>$</span></div></div>',
    '<div data-readable><div role="tab"><span data-probe>About</span></div></div>',
  ];
  it.each(CASES)("%s", (html) => {
    // What the phone decided before readable regions existed.
    load("body { -webkit-user-select: none; user-select: none; }", PHONE);
    const without = effective(mount(html));
    for (const s of sheets) s.remove();
    load(selectionRules(), PHONE);
    expect(effective(mount(html))).toBe(without);
  });
});
