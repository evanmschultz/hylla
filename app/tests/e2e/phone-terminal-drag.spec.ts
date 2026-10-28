import { collectBrowserErrors } from "./console-collectors";
import { expect, type Page, test } from "./protocol-capture";

/**
 * A finger dragged down a phone terminal goes back through its history, in a
 * real engine: a real xterm holding 400 lines, in a pane marked and sized as a
 * mirrored terminal's is (`TerminalPane`), with the phone's own drag handler
 * and the phone page's own selection keeper installed (`mobile/main.tsx`).
 *
 * The phone build's page needs a paired desktop to hold a terminal at all, so
 * the pieces it is made of are mounted on a page Vite serves.
 */

async function mountTerminal(page: Page): Promise<void> {
  await page.goto("/kanban.html");
  await page.addScriptTag({
    type: "module",
    content: [
      'import "/node_modules/@xterm/xterm/css/xterm.css";',
      'import { Terminal } from "/node_modules/@xterm/xterm/lib/xterm.mjs";',
      'import { trackTouchScroll } from "/src/modules/terminal/lib/touchScroll.ts";',
      'import { keepSelectionDrag } from "/src/mobile/selectionDrag.ts";',
      // One drawn row, as the page lays it out: the mirror's own measure
      // imports the whole session module, which needs a desktop to listen to.
      'const drawnRowHeight = (t) => t.element.querySelector(".xterm-rows > div").getBoundingClientRect().height;',
      "keepSelectionDrag(window);",
      'const words = document.createElement("p");',
      'words.dataset.testid = "readable";',
      'words.textContent = "Text elsewhere on the page that a reader selected.";',
      'words.style.cssText = "position:fixed;left:0;top:0;margin:0;z-index:2147483647;user-select:text;-webkit-user-select:text";',
      "document.body.append(words);",
      'const pane = document.createElement("div");',
      'pane.dataset.mirrorScroll = "";',
      'pane.dataset.testid = "drag-pane";',
      'pane.style.cssText = "position:fixed;left:0;top:40px;width:360px;height:300px;overflow:auto;touch-action:none;z-index:2147483647";',
      'const host = document.createElement("div");',
      'host.style.cssText = "width:100%;height:100%";',
      "pane.append(host);",
      "document.body.append(pane);",
      "const term = new Terminal({ rows: 12, cols: 40, scrollback: 1000, fontSize: 14 });",
      "term.open(host);",
      'await new Promise((done) => term.write(Array.from({ length: 400 }, (_, i) => "line " + i).join("\\r\\n"), done));',
      "trackTouchScroll(pane, {",
      "  scroller: () => pane,",
      "  reach: () => Math.max(0, term.rows * drawnRowHeight(term) - pane.clientHeight),",
      "  term: () => term,",
      "  rowHeight: () => drawnRowHeight(term),",
      "});",
      "window.__term = term;",
    ].join("\n"),
  });
  await page.waitForFunction(() => "__term" in window);
}

/**
 * A one-finger drag down the grid, as touch events a finger sends, landing on
 * the grid xterm draws. Returns how far back the view moved, in rows.
 */
function dragDown(page: Page, px: number): Promise<number> {
  return page.evaluate((travel) => {
    type Term = { buffer: { active: { viewportY: number } } };
    const term = (window as unknown as { __term: Term }).__term;
    const grid = document.querySelector(
      '[data-testid="drag-pane"] .xterm-screen',
    );
    if (grid === null) throw new Error("no grid");
    const box = grid.getBoundingClientRect();
    const x = box.left + 40;
    const top = box.top + 20;
    const before = term.buffer.active.viewportY;
    const send = (type: string, y: number) => {
      const at = { clientX: x, clientY: y };
      const e = new Event(type, { bubbles: true, cancelable: true });
      const touches = type === "touchend" ? [] : [at];
      Object.defineProperty(e, "touches", { value: touches });
      Object.defineProperty(e, "changedTouches", { value: [at] });
      grid.dispatchEvent(e);
    };
    send("touchstart", top);
    for (let y = top; y <= top + travel; y += 10) send("touchmove", y);
    send("touchend", top + travel);
    return before - term.buffer.active.viewportY;
  }, px);
}

function selectReadable(page: Page): Promise<string> {
  return page.getByTestId("readable").evaluate((el) => {
    const text = el.firstChild;
    if (!(text instanceof Text)) throw new Error("no text");
    const range = document.createRange();
    range.setStart(text, 0);
    range.setEnd(text, 4);
    const selection = getSelection();
    selection?.removeAllRanges();
    selection?.addRange(range);
    return selection?.toString() ?? "";
  });
}

test.describe("dragging a phone terminal", () => {
  test("goes back through its history, with or without text selected elsewhere", async ({
    page,
  }, testInfo) => {
    test.skip(
      !testInfo.project.name.endsWith("375x667"),
      "a phone-sized page only; the engine is what matters",
    );
    const errors = collectBrowserErrors(page);
    await mountTerminal(page);

    // The control: nothing selected, and the drag reaches the history.
    const plain = await dragDown(page, 150);
    expect(plain, "rows moved back with nothing selected").toBeGreaterThan(3);

    // A selection the reader left elsewhere on the page.
    expect(await selectReadable(page)).toBe("Text");
    const selected = await dragDown(page, 150);
    expect(selected, "rows moved back with text selected").toBeGreaterThan(3);

    await page.screenshot({
      path: testInfo.outputPath(
        `phone-terminal-drag-${testInfo.project.name}.png`,
      ),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
