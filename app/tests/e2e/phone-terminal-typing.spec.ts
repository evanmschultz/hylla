import { expect, type Page, test } from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";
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
