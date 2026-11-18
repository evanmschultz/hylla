import { boardTile } from "./board-tile";
import { openPinnedBox } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import {
  fakeKeyboard,
  mountPhoneHandling,
  showKeyboard,
} from "./fake-keyboard";
import { expect, type Page, type TestInfo, test } from "./protocol-capture";
import {
  type ConnectedSession,
  connectSession,
  workWrite,
  workWrites,
} from "./work-writes";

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
  const held: ConnectedSession[] = [];
  test.afterEach(async () => {
    await Promise.all(held.splice(0).map((s) => s.end()));
  });

  test("typed, scrolled and arrowed through, the search field and Close stay whole", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const id = mint(info);
    await page.addInitScript(fakeKeyboard);
    await page.goto(KANBAN_URL);
    const opener = await boardTile(page, id, { firstRead: 60_000 });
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
    const list = form.getByRole("listbox", { name: "What you can link" });
    await expect(list).toBeVisible();
    await expect(form.getByRole("option").first()).toBeVisible();
    // The old rows stay, marked busy, until the rows for "e" are drawn; the
    // scroll and replay below need those rows, as a person waits for them.
    await expect(list).not.toHaveAttribute("aria-busy", "true");
    await expectHeadShown(page, info, "typed");
    await page.screenshot({
      path: info.outputPath(`picker-typed-${info.project.name}.png`),
    });

    // The card's pinned area settles a frame after the rows are drawn: the
    // replay below needs it scrolled, as it is once a person can act.
    const dockScroll = () =>
      form
        .locator("[data-link-picker]")
        .evaluate(
          (picker) =>
            picker.closest<HTMLElement>("[data-card-dock]")?.scrollTop ?? -1,
        );
    await expect.poll(dockScroll).toBeGreaterThanOrEqual(24);

    // A finger scrolls the list to its end.
    await list.evaluate((el) => {
      el.scrollTop = el.scrollHeight;
      el.dispatchEvent(new Event("scroll"));
    });
    await expectHeadShown(page, info, "list scrolled to its end");
    await expect.poll(dockScroll).toBeGreaterThanOrEqual(24);

    const shifted = await form
      .locator("[data-link-picker]")
      .evaluate((picker) => {
        const area = picker.closest<HTMLElement>("[data-card-dock]");
        if (!area) throw new Error("no pinned picker area");
        const before = picker.getBoundingClientRect();
        const scroll = area.scrollTop;
        if (scroll < 24)
          throw new Error("picker has no 24px scroll-only replay room");
        area.scrollTop = scroll - 24;
        const after = picker.getBoundingClientRect();
        area.dispatchEvent(new Event("scroll"));
        return {
          heightBefore: before.height,
          heightAfter: after.height,
          drop: after.top - before.top,
        };
      });
    expect(shifted.heightAfter).toBe(shifted.heightBefore);
    expect(shifted.drop).toBe(24);
    await expectHeadShown(page, info, "scroll-only dock shift is corrected");
    const settled = await form
      .locator("[data-link-picker]")
      .evaluate(async (picker) => {
        const area = picker.closest<HTMLElement>("[data-card-dock]");
        if (!area) throw new Error("no pinned picker area");
        const samples: number[] = [];
        for (let i = 0; i < 6; i++) {
          await new Promise<void>((resolve) =>
            requestAnimationFrame(() => resolve()),
          );
          samples.push(area.scrollTop);
        }
        return samples;
      });
    expect(
      new Set(settled).size,
      "correcting scroll settles without a loop",
    ).toBe(1);

    // The arrow keys walk down the list; cmdk brings each row into view.
    for (let i = 0; i < 12; i++) await page.keyboard.press("ArrowDown");
    await expectHeadShown(page, info, "arrowed down");
    await page.screenshot({
      path: info.outputPath(`picker-arrowed-${info.project.name}.png`),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a pinned mention list recovers a scroll-only shift and keeps keyboard selection", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const id = mint(info);
    const prefix = `mention-${stamp(info)}`;
    const names = Array.from(
      { length: 20 },
      (_, i) => `${prefix}-${String(i).padStart(2, "0")}`,
    );
    for (const author of names)
      workWrite("hylla_card_comment", {
        card_key: id.split("/").at(-1),
        author,
        body: "A mention choice.",
      });
    // The @ list offers only names an agent holds now, so each writer is
    // held for the case. They start together: one after another would take
    // most of the case's time.
    const starts = await Promise.allSettled(
      names.map((name) => connectSession(name)),
    );
    for (const s of starts) if (s.status === "fulfilled") held.push(s.value);
    const refused = starts.find(
      (s): s is PromiseRejectedResult => s.status === "rejected",
    );
    if (refused !== undefined) throw refused.reason;
    await page.addInitScript(fakeKeyboard);
    await page.goto(KANBAN_URL);
    const opener = await boardTile(page, id, { firstRead: 60_000 });
    await expect(opener).toBeVisible({ timeout: 60_000 });
    await opener.click();
    await mountPhoneHandling(page);
    const detail = page.getByTestId("kanban-card-detail");
    await openPinnedBox(detail);
    const form = detail.getByTestId("kanban-comment-form");
    const box = form.getByRole("textbox");
    await box.focus();
    await showKeyboard(
      page,
      Math.round((page.viewportSize()?.height ?? 0) * 0.45),
    );
    await page.keyboard.type(`Hello @${prefix}`);
    const list = form.getByRole("listbox", { name: "Who to mention" });
    await expect(list.getByRole("option")).toHaveCount(names.length);
    await expect(box).toBeFocused();
    // The card's author is not held, so the comment starts at the defaults.
    const startTo = JSON.parse(
      (await form
        .locator("[data-composer-to]")
        .getAttribute("data-recipients")) ?? "[]",
    ) as string[];
    expect(startTo).not.toContain(ORCH);
    const faults = (active: boolean) =>
      form.locator("[data-mention-picker]").evaluate((picker, checkActive) => {
        const area = picker.closest<HTMLElement>("[data-card-dock]");
        const form = picker.closest("form");
        const box = form?.querySelector<HTMLTextAreaElement>("textarea");
        if (!area || !box || !visualViewport)
          return ["missing mention geometry"];
        let top = area.getBoundingClientRect().top + area.clientTop;
        for (const held of form?.querySelectorAll<HTMLElement>(
          "[data-composer-held]",
        ) ?? [])
          if (held.offsetHeight > 0)
            top = Math.max(top, held.getBoundingClientRect().bottom);
        const bottom = Math.min(
          area.getBoundingClientRect().bottom,
          visualViewport.offsetTop + visualViewport.height,
        );
        const bounds = picker.getBoundingClientRect();
        const faults: string[] = [];
        if (bounds.top < top - 0.5 || bounds.bottom > bottom + 0.5)
          faults.push(
            `mention picker ${bounds.top}..${bounds.bottom} outside ${top}..${bottom}`,
          );
        if (document.activeElement !== box) faults.push("textbox lost focus");
        const selected = document.getElementById(
          box.getAttribute("aria-activedescendant") ?? "",
        );
        if (
          !selected ||
          !picker.contains(selected) ||
          selected.getAttribute("aria-selected") !== "true"
        )
          faults.push("no selected mention");
        else if (checkActive) {
          const at = selected.getBoundingClientRect();
          if (
            at.top < Math.max(top, bounds.top) - 0.5 ||
            at.bottom > Math.min(bottom, bounds.bottom) + 0.5
          )
            faults.push("selected mention outside list");
        }
        return faults;
      }, active);
    await expect.poll(() => faults(true)).toEqual([]);
    expect(await list.evaluate((el) => el.scrollHeight > el.clientHeight)).toBe(
      true,
    );
    await list.evaluate((el) => {
      el.scrollTop = el.scrollHeight;
      el.dispatchEvent(new Event("scroll"));
    });
    await expect.poll(() => faults(false)).toEqual([]);
    for (let i = 0; i < 12; i++) await page.keyboard.press("ArrowDown");
    await expect.poll(() => faults(true)).toEqual([]);
    const shifted = await form
      .locator("[data-mention-picker]")
      .evaluate((picker) => {
        const area = picker.closest<HTMLElement>("[data-card-dock]");
        if (!area || area.scrollTop < 24)
          throw new Error("mention picker has no 24px replay room");
        const before = picker.getBoundingClientRect();
        area.scrollTop -= 24;
        const after = picker.getBoundingClientRect();
        area.dispatchEvent(new Event("scroll"));
        return {
          heightBefore: before.height,
          heightAfter: after.height,
          drop: after.top - before.top,
        };
      });
    expect(shifted.heightAfter).toBe(shifted.heightBefore);
    expect(shifted.drop).toBe(24);
    await expect
      .poll(() => faults(true), {
        message: "mention scroll-only dock shift is corrected",
      })
      .toEqual([]);
    const settled = await list.evaluate(async (el) => {
      const area = el.closest<HTMLElement>("[data-card-dock]");
      const picker = el.closest<HTMLElement>("[data-mention-picker]");
      const form = el.closest("form");
      const box = form?.querySelector<HTMLTextAreaElement>("textarea");
      if (!area || !picker || !box) throw new Error("no mention geometry");
      const samples: { scrollTop: number; faults: string[] }[] = [];
      for (let i = 0; i < 6; i++) {
        await new Promise<void>((resolve) =>
          requestAnimationFrame(() => resolve()),
        );
        const faults: string[] = [];
        let top = area.getBoundingClientRect().top + area.clientTop;
        for (const held of form?.querySelectorAll<HTMLElement>(
          "[data-composer-held]",
        ) ?? [])
          if (held.offsetHeight > 0)
            top = Math.max(top, held.getBoundingClientRect().bottom);
        if (!visualViewport) throw new Error("no visual viewport");
        const bottom = Math.min(
          area.getBoundingClientRect().bottom,
          visualViewport.offsetTop + visualViewport.height,
        );
        const bounds = picker.getBoundingClientRect();
        if (bounds.top < top - 0.5 || bounds.bottom > bottom + 0.5)
          faults.push("mention picker outside dock or keyboard bounds");
        if (document.activeElement !== box) faults.push("textbox lost focus");
        const selected = document.getElementById(
          box.getAttribute("aria-activedescendant") ?? "",
        );
        if (
          !selected ||
          !picker.contains(selected) ||
          selected.getAttribute("aria-selected") !== "true"
        )
          faults.push("no selected mention");
        else {
          const at = selected.getBoundingClientRect();
          const listBounds = el.getBoundingClientRect();
          if (
            at.top < Math.max(top, bounds.top, listBounds.top) - 0.5 ||
            at.bottom > Math.min(bottom, bounds.bottom, listBounds.bottom) + 0.5
          )
            faults.push("selected mention outside list");
        }
        samples.push({ scrollTop: area.scrollTop, faults });
      }
      return samples;
    });
    expect(
      settled.map((sample) => sample.faults),
      JSON.stringify(settled),
    ).toEqual(Array.from({ length: 6 }, () => []));
    const positions = settled
      .map((sample) => sample.scrollTop)
      .filter((position, i, all) => i === 0 || position !== all[i - 1]);
    const directions = positions
      .slice(1)
      .map((position, i) => Math.sign(position - positions[i]));
    // No reversal in these six frames; this does not prove convergence past the window.
    expect(
      new Set(directions).size,
      `mention correction does not reverse: ${JSON.stringify(settled)}`,
    ).toBeLessThanOrEqual(1);
    const chosen = await list
      .locator('[aria-selected="true"]')
      .getAttribute("data-mention-name");
    expect(chosen).not.toBeNull();
    await page.screenshot({
      path: info.outputPath(`mention-open-corrected-${info.project.name}.png`),
    });
    expect(
      await faults(true),
      "mention remains visible after screenshot",
    ).toEqual([]);
    await page.keyboard.press("Enter");
    await expect(list).toHaveCount(0);
    await expect(form.locator("[data-mention-shown]")).toHaveText(`@${chosen}`);
    await expect(form.locator("[data-composer-to]")).toHaveAttribute(
      "data-recipients",
      JSON.stringify([...startTo, chosen]),
    );
    const kept = await box.inputValue();
    await page.keyboard.type(` @${prefix}`);
    await expect(list).toBeVisible();
    const beforeEscape = await box.inputValue();
    await page.keyboard.press("Escape");
    await expect(list).toHaveCount(0);
    await expect(box).toHaveValue(beforeEscape);
    expect(beforeEscape.startsWith(kept)).toBe(true);
    await expect(box).toBeFocused();
    await page.screenshot({
      path: info.outputPath(`mention-scroll-${info.project.name}.png`),
    });
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
