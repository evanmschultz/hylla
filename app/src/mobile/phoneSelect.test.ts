// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

const CSS = readFileSync(resolve(__dirname, "phoneSelect.css"), "utf8");
const MAIN = readFileSync(resolve(__dirname, "main.tsx"), "utf8");
/** The desktop rule the phone sheet replaces, as `globals.css` states it. */
const DESKTOP = "body { -webkit-user-select: none; user-select: none; }";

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

describe("phone: what is read selects, what is pressed does not", () => {
  let sheets: HTMLStyleElement[];
  const load = (...css: string[]) => {
    sheets = css.map((text) => {
      const style = document.createElement("style");
      style.textContent = text;
      document.head.appendChild(style);
      return style;
    });
  };
  beforeEach(() => load(DESKTOP, CSS));
  afterEach(() => {
    for (const s of sheets) s.remove();
    document.body.innerHTML = "";
  });

  const READ: [string, string][] = [
    ["a paragraph", "<p data-probe>text</p>"],
    ["a bare div", "<div><span data-probe>text</span></div>"],
    ["a question heading", "<ul><li><h4 data-probe>text</h4></li></ul>"],
    [
      "text under a region that turns selection off",
      '<div style="user-select:none"><main><div data-probe>text</div></main></div>',
    ],
    [
      "a paragraph under such a region",
      '<div style="user-select:none"><p data-probe>text</p></div>',
    ],
    ["an alert", '<div role="alert"><span data-probe>text</span></div>'],
    ["a field in a label", "<label><textarea data-probe></textarea></label>"],
    [
      "an opt-in inside a button",
      '<button><code class="select-text" data-probe>x</code></button>',
    ],
    [
      "a terminal's text laid over its grid",
      '<div class="xterm"><div class="xterm-screen"><div class="hylla-term-text"><div><div data-probe>$ ls</div></div></div></div></div>',
    ],
    [
      "a wide glyph in that text",
      '<div class="xterm"><div class="hylla-term-text"><div><span data-probe>界</span></div></div></div>',
    ],
  ];
  it.each(READ)("%s selects", (_name, html) => {
    expect(effective(mount(html))).toBe("text");
  });

  const PRESSED: [string, string][] = [
    ["a button", "<button data-probe>Send</button>"],
    ["a paragraph in a button", "<button><p data-probe>Open</p></button>"],
    ["a label", "<label data-probe>Name</label>"],
    ["a disclosure", "<details><summary data-probe>More</summary></details>"],
    ["a tab", '<div role="tab"><span data-probe>About</span></div>'],
    ["the tab bar", "<nav><span data-probe>Board</span></nav>"],
    [
      "a terminal row",
      '<div class="xterm"><div><span data-probe>$ ls</span></div></div>',
    ],
    [
      "a board column's title",
      "<div data-press-region><section><div><span data-probe>Backlog</span></div></section></div>",
    ],
    [
      "the empty body of a board column",
      "<div data-press-region><section><div data-probe></div></section></div>",
    ],
  ];
  it.each(PRESSED)("%s does not", (_name, html) => {
    expect(effective(mount(html))).toBe("none");
  });

  // No browser off the phone knows the callout, so the rule itself is read:
  // a hold on the board opens no Copy / Look Up / Translate menu.
  it("a press region turns the system's callout off", () => {
    const rules = CSS.replace(/\/\*[\s\S]*?\*\//g, "").split("}");
    const rule = rules.find((block) =>
      block
        .split("{")[0]
        .split(",")
        .some((s) => s.trim() === "[data-press-region]"),
    );
    expect(rule, "a rule names [data-press-region]").toBeDefined();
    const selectors = (rule ?? "").split("{")[0];
    expect(selectors).toMatch(/\[data-press-region\] \*/);
    expect(rule).toMatch(/-webkit-touch-callout:\s*none;/);
    expect(rule).toMatch(/-webkit-user-select:\s*none;/);
  });

  it("the desktop rule alone selects nothing, so these cases can fail", () => {
    for (const s of sheets) s.remove();
    load(DESKTOP);
    expect(effective(mount("<p data-probe>text</p>"))).toBe("none");
  });

  it("is loaded by the phone entry, after the sheet it overrides", () => {
    const globals = MAIN.indexOf('import "../styles/globals.css"');
    const phone = MAIN.indexOf('import "./phoneSelect.css"');
    expect(globals).toBeGreaterThanOrEqual(0);
    expect(phone).toBeGreaterThan(globals);
  });

  it("spells every rule both ways: WebKit reads only the prefixed one", () => {
    const plain = CSS.match(/^\s*user-select:/gm) ?? [];
    const prefixed = CSS.match(/^\s*-webkit-user-select:/gm) ?? [];
    expect(plain.length).toBeGreaterThan(0);
    expect(prefixed.length).toBe(plain.length);
  });
});
