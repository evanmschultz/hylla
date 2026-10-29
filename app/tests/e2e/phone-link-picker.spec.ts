import { openPinnedBox } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import {
  fakeKeyboard,
  mountPhoneHandling,
  showKeyboard,
} from "./fake-keyboard";
import { expect, type Page, type TestInfo, test } from "./protocol-capture";
import { workWrite, workWrites } from "./work-writes";

/**
 * THE `[[` PICKER'S SEARCH FIELD AND CLOSE STAY IN SIGHT on a phone with the
 * keyboard up, against the live devserver: however its list is scrolled, by
 * a finger or by the arrow keys, both are whole, under the comment box's held
 * label line, above the keyboard, and on top. On the phone they were seen
 * scrolled under the held "Comment / To:" line, cut in half.
 *
 * The phone build's own page needs a paired desktop, so this runs the board
 * page with the phone's keyboard handling mounted as the phone entry mounts
 * it (`fake-keyboard.ts`). The real keyboard is checked on the simulator.
 */

const KANBAN_URL = "/kanban.html";
const ORCH = "e2e-orchestrator";

test.skip(
  ({ viewport }) => viewport?.width !== 375,
  "a phone's size: the 375x667 projects run it",
);

/** A short stamp no other project, test or retry shares. */
function stamp(info: TestInfo): string {
  const raw = `${info.project.name}-${info.testId}-${info.retry}-${Date.now().toString(36)}`;
  let h = 0;
  for (const c of raw) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return `${h.toString(36)}${Date.now().toString(36).slice(-4)}`;
}

/** A card with a few agents' comments, so every group of the list fills. */
function mint(info: TestInfo): string {
  const s = stamp(info);
  const key = `e2e-picker-${s}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: ORCH,
    column: "backlog",
    title: `Picker ${s}`,
    body: "Minted by phone-link-picker.spec.ts.",
  }) as { node_id: string };
  for (const [agentId, body] of [
    [`e2e-builder-${s}`, "Built it."],
    [`e2e-reviewer-${s}`, "Reviewed it."],
    [`e2e-tester-${s}`, "Tested it."],
  ] as const)
    workWrites(
      [["hylla_card_comment", { card_id: key, agent_id: agentId, body }]],
      { cardKey: key, agentId },
    );
  return card.node_id;
}

/**
 * What of the picker is out of sight: its search field or Close above what is
 * held at the top of the pinned area, under the keyboard, or drawn over; or
 * its list running on under the keyboard.
 */
function pickerHeadFaults(): string[] {
  const picker = document.querySelector<HTMLElement>("[data-link-picker]");
  if (picker === null) return ["no picker"];
  const field = picker.querySelector<HTMLElement>("[cmdk-input]");
  const close = [
    ...picker.querySelectorAll<HTMLElement>(
      'button[aria-label="Close, keep [[ as text"]',
    ),
  ].find((b) => b.offsetHeight > 0);
  const dock = picker.closest<HTMLElement>("[data-card-dock]");
  const form = picker.closest<HTMLElement>("form");
  const vv = window.visualViewport;
  if (field === null || close === undefined || dock === null || vv === null)
    return ["no field, Close, pinned area or visual viewport"];
  const area = dock.getBoundingClientRect();
  let top = area.top + dock.clientTop;
  for (const held of form?.querySelectorAll<HTMLElement>(
    "[data-composer-held]",
  ) ?? [])
    if (held.offsetHeight > 0)
      top = Math.max(top, held.getBoundingClientRect().bottom);
  const bottom = Math.min(area.bottom, vv.offsetTop + vv.height);
  const faults: string[] = [];
  for (const [name, el] of [
    ["search field", field],
    ["Close", close],
  ] as const) {
    const r = el.getBoundingClientRect();
    const at = `${Math.round(r.top)}..${Math.round(r.bottom)} in ${Math.round(top)}..${Math.round(bottom)}`;
    if (r.top < top - 0.5) faults.push(`${name} under what is held: ${at}`);
    else if (r.bottom > bottom + 0.5)
      faults.push(`${name} under the keyboard: ${at}`);
    else {
      const hit = document.elementFromPoint(
        r.left + r.width / 2,
        r.top + r.height / 2,
      );
      if (hit === null || !(el.contains(hit) || hit.contains(el)))
        faults.push(`${name} drawn over by ${hit?.outerHTML.slice(0, 80)}`);
    }
  }
  // The list's foot too: run on under the keyboard, a finger scrolling past
  // the list's end scrolls the pinned area, and the search field goes with it.
  const foot = picker.getBoundingClientRect().bottom;
  if (foot > bottom + 0.5)
    faults.push(
      `the list under the keyboard: picker ends at ${Math.round(foot)}, past ${Math.round(bottom)}`,
    );
  return faults;
}

async function expectHeadShown(
  page: Page,
  info: TestInfo,
  what: string,
): Promise<void> {
  await expect
    .poll(() => page.evaluate(pickerHeadFaults), {
      message: what,
      timeout: 3_000,
    })
    .toEqual([])
    .catch(async (e) => {
      await page.screenshot({
        path: info.outputPath(`picker-cut-${what.replace(/\W+/g, "-")}.png`),
      });
      throw e;
    });
}

test.describe("phone: the [[ picker keeps its search field in sight (live devserver)", () => {
  test("typed, scrolled and arrowed through, the search field and Close stay whole", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const id = mint(info);
    await page.addInitScript(fakeKeyboard);
    await page.goto(KANBAN_URL);
    const opener = page.locator(`[data-board-card-id="${id}"]`);
    await expect(opener).toBeVisible({ timeout: 60_000 });
    await opener.click();
    await mountPhoneHandling(page);
    const detail = page.getByTestId("kanban-card-detail");
    await openPinnedBox(detail);
    const form = detail.getByTestId("kanban-comment-form");
    const box = form.getByRole("textbox");
    await box.focus();
    const height = page.viewportSize()?.height ?? 0;
    await showKeyboard(page, Math.round(height * 0.45));

    await page.keyboard.type("Look at [[");
    const field = form.getByRole("combobox");
    await expect(field).toBeFocused();
    await expectHeadShown(page, info, "opened");
    // Typed words that match many files, cards, comments and people.
    await page.keyboard.type("e");
    await expect(
      form.getByRole("listbox", { name: "What you can link" }),
    ).toBeVisible();
    await expect(form.getByRole("option").first()).toBeVisible();
    await expectHeadShown(page, info, "typed");
    await page.screenshot({
      path: info.outputPath(`picker-typed-${info.project.name}.png`),
    });

    // A finger scrolls the list to its end.
    await form
      .getByRole("listbox", { name: "What you can link" })
      .evaluate((list) => {
        list.scrollTop = list.scrollHeight;
        list.dispatchEvent(new Event("scroll"));
      });
    await expectHeadShown(page, info, "list scrolled to its end");

    // The arrow keys walk down the list; cmdk brings each row into view.
    for (let i = 0; i < 12; i++) await page.keyboard.press("ArrowDown");
    await expectHeadShown(page, info, "arrowed down");
    await page.screenshot({
      path: info.outputPath(`picker-arrowed-${info.project.name}.png`),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
