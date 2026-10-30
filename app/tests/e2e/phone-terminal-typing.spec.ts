import { collectBrowserErrors } from "./console-collectors";
import { expect, type Page, test } from "./protocol-capture";
import { expectSteady } from "./steady";

/**
 * The phone terminal's typing in a real WebKit: each key reaches the terminal
 * once, and nothing is left in xterm's hidden field for iOS to act on.
 *
 * No desktop browser orders keyboard events the way iOS can, so the doubled
 * space itself is proven in `phoneTyping.test.ts`; here the engine shows what
 * the fix removes. xterm on its own lets the space, capitals and punctuation
 * into the hidden field, and the phone's handler keeps it empty.
 *
 * The phone build's page needs a paired desktop, so this mounts a real xterm
 * with the phone's handler on a page Vite serves, as the phone does
 * (`rendererPool.ts`).
 */

const TYPED = "a b  C!";

async function mountTerminals(page: Page): Promise<void> {
  await page.goto("/kanban.html");
  await page.addScriptTag({
    type: "module",
    content: [
      'import { Terminal } from "/node_modules/@xterm/xterm/lib/xterm.mjs";',
      'import { takePhoneKey } from "/src/modules/terminal/lib/phoneTyping.ts";',
      'for (const [id, phone] of [["xterm", false], ["phone", true]]) {',
      '  const host = document.createElement("div");',
      '  host.style.cssText = "position:fixed;left:0;width:360px;height:200px;z-index:2147483647";',
      '  host.style.top = phone ? "220px" : "0px";',
      "  document.body.append(host);",
      "  const term = new Terminal();",
      "  term.open(host);",
      '  term.element.querySelector(".xterm-screen").dataset.testid = id + "-screen";',
      "  const sent = [];",
      "  term.onData((d) => sent.push(d));",
      "  if (phone) term.attachCustomKeyEventHandler((e) => !takePhoneKey(term, e));",
      '  window["__" + id] = { term, sent };',
      "}",
      "window.__mounted = true;",
    ].join("\n"),
  });
  await page.waitForFunction(() => "__mounted" in window);
}

async function typeInto(page: Page, id: "xterm" | "phone") {
  await page.evaluate((which) => {
    const t = (
      window as unknown as Record<string, { term: { focus(): void } }>
    )[`__${which}`];
    t.term.focus();
  }, id);
  await page.keyboard.type(TYPED);
  return page.evaluate((which) => {
    const t = (
      window as unknown as Record<
        string,
        { term: { textarea?: HTMLTextAreaElement }; sent: string[] }
      >
    )[`__${which}`];
    return { sent: t.sent.join(""), field: t.term.textarea?.value ?? null };
  }, id);
}

/**
 * A real xterm in a pane that scrolls, as a mirrored terminal's is
 * (`TerminalPane`): focused, its cursor on the last row, and then drawn at a
 * smaller font, as the mirror does to fit a grid it did not size. xterm leaves
 * its input field where the cursor's row was at the larger font, which is now
 * under the grid's last row.
 *
 * Two of them: `mirror` is marked as the app marks a mirrored pane, and
 * `plain` is the same pane unmarked, the control.
 */
async function mountPanes(page: Page): Promise<void> {
  await page.goto("/kanban.html");
  await page.addScriptTag({
    type: "module",
    content: [
      'import "/node_modules/@xterm/xterm/css/xterm.css";',
      'import { Terminal } from "/node_modules/@xterm/xterm/lib/xterm.mjs";',
      "const frames = async (n) => { for (let i = 0; i < n; i += 1) await new Promise((r) => requestAnimationFrame(() => r())); };",
      'for (const [id, top] of [["plain", 0], ["mirror", 220]]) {',
      '  const pane = document.createElement("div");',
      '  pane.dataset.testid = id + "-pane";',
      '  if (id === "mirror") pane.dataset.mirrorScroll = "";',
      '  pane.style.cssText = "position:fixed;left:0;width:360px;height:200px;overflow:auto;z-index:2147483647";',
      '  pane.style.top = top + "px";',
      '  const host = document.createElement("div");',
      '  host.style.cssText = "width:100%;height:100%";',
      "  pane.append(host);",
      "  document.body.append(pane);",
      "  const term = new Terminal({ rows: 30, cols: 40, scrollback: 1000, fontSize: 14 });",
      "  term.open(host);",
      '  term.element.querySelector(".xterm-screen").dataset.testid = id + "-screen";',
      '  term.textarea.dataset.testid = id + "-field";',
      "  term.focus();",
      '  await new Promise((done) => term.write(Array.from({ length: 400 }, (_, i) => "line " + i).join("\\r\\n"), done));',
      "  await frames(3);",
      "  term.options.fontSize = 9;",
      "  await frames(3);",
      "}",
      "window.__panes = true;",
    ].join("\n"),
  });
  await page.waitForFunction(() => "__panes" in window);
}

/**
 * Where a pane's grid ends, in CSS px: how far under its last row xterm's
 * input field was left, and how far past that row the pane scrolls.
 */
function gridEnd(
  page: Page,
  id: "plain" | "mirror",
): Promise<{ fieldUnder: number; scrollsPast: number }> {
  return page.evaluate((which) => {
    const at = (part: string): HTMLElement => {
      const el = document.querySelector<HTMLElement>(
        `[data-testid="${which}-${part}"]`,
      );
      if (el === null) throw new Error(`no ${which}-${part}`);
      return el;
    };
    const pane = at("pane");
    const fieldUnder =
      at("field").getBoundingClientRect().top -
      at("screen").getBoundingClientRect().bottom;
    pane.scrollTop = pane.scrollHeight;
    return {
      fieldUnder,
      scrollsPast:
        pane.getBoundingClientRect().bottom -
        at("screen").getBoundingClientRect().bottom,
    };
  }, id);
}

test.describe("a mirrored terminal's pane", () => {
  test("scrolls to its grid's last row and no further", async ({
    page,
  }, testInfo) => {
    test.skip(
      !testInfo.project.name.endsWith("375x667"),
      "a phone-sized page only; the engine is what matters",
    );
    await mountPanes(page);

    // The control: the field left under the grid lets an unmarked pane
    // scroll on into the empty space below the last row.
    const plain = await gridEnd(page, "plain");
    expect(plain.fieldUnder, "the field is under the grid").toBeGreaterThan(50);
    expect(plain.scrollsPast, "an unmarked pane scrolls on").toBeGreaterThan(
      50,
    );

    // The same field in a mirrored pane: scrolled as far as it goes, the
    // grid's last row is at the pane's bottom edge.
    const mirror = await gridEnd(page, "mirror");
    expect(mirror.fieldUnder).toBeGreaterThan(50);
    expect(Math.abs(mirror.scrollsPast)).toBeLessThanOrEqual(1);
  });
});

test.describe("typing into the phone's terminal", () => {
  test("each key reaches the terminal once and the hidden field stays empty", async ({
    page,
  }, testInfo) => {
    test.skip(
      !testInfo.project.name.endsWith("375x667"),
      "a phone-sized page only; the engine is what matters",
    );
    const errors = collectBrowserErrors(page);
    await mountTerminals(page);

    // The control: xterm alone keeps what it did not cancel.
    const plain = await typeInto(page, "xterm");
    expect(plain.sent).toBe(TYPED);
    expect(plain.field).not.toBe("");

    // The grid holds still under the keys: a view that shifts as each one
    // lands is read as the terminal jumping.
    let phone = { sent: "", field: null as string | null };
    await expectSteady(page, ["phone-screen"], async () => {
      phone = await typeInto(page, "phone");
    });
    expect(phone.sent).toBe(TYPED);
    expect(phone.field).toBe("");

    await page.screenshot({
      path: testInfo.outputPath(
        `phone-terminal-typing-${testInfo.project.name}.png`,
      ),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
