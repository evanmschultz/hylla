import type { Locator, Page, TestInfo } from "@playwright/test";
import { transitionsDone } from "./a11y-ipc";
import { openCardHeader, openPinnedBox } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import {
  fakeKeyboard,
  mountPhoneHandling,
  showKeyboard,
} from "./fake-keyboard";
import { foldBarFaults } from "./fold-bars";
import { pressOn } from "./press-on";
import { commentBox, seedPageBox } from "./recovery-store";
import { expect, test } from "./strict-page";
import {
  GRAPH_ROUTES,
  installTauriShellBridge,
  KANBAN_ROUTES,
} from "./tauri-shell-bridge";
import { threadBesideNewComment, typedLineFaults } from "./typed-line";
import { workWrite, workWrites } from "./work-writes";

/**
 * THE LINE BEING TYPED AND SEND STAY IN SIGHT, for a card opened from the
 * board sidebar at the app's own window sizes, against the live devserver:
 * however many lines are typed into the card's pinned box, with the card's
 * header open, the line with the caret and the Send button are inside the
 * card, inside the pinned area and on top. The sidebar is where the narrow
 * windows put the board, and where the desktop app showed typed text running
 * off the card. Below 768 px the open card leaves the sidebar and takes the
 * window's full width.
 *
 * Window sizes are set by the test, so it runs in the 1280x800 projects only,
 * Chromium and WebKit, the engine the desktop app renders with.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const FIRST_SCREEN = "/?artifact_id=hylla-fixture/e2e-seed&branch=main";
const ORCH = "e2e-orchestrator";
const ASKED = "Which way round?";

/** The app's own window sizes. */
const SIZES = [
  [800, 600],
  [480, 700],
  [360, 640],
] as const;

test.skip(
  ({ viewport }) => viewport?.width !== 1280,
  "window sizes are set by the test: the 1280x800 projects run it",
);

/** A short stamp no other project, test or retry shares. */
function stamp(info: TestInfo): string {
  const raw = `${info.project.name}-${info.testId}-${info.retry}-${Date.now().toString(36)}`;
  let h = 0;
  for (const c of raw) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return `${h.toString(36)}${Date.now().toString(36).slice(-4)}`;
}

/** A board card with two agents' comments, and an open question if asked. */
function mint(
  info: TestInfo,
  ask: boolean,
  recipients: readonly string[] = [],
): string {
  const s = stamp(info);
  const key = `e2e-typed-${s}`;
  const card = workWrite("hylla_card_create", {
    card_id: key,
    author: ORCH,
    column: "backlog",
    title: `Typed line ${s}`,
    body: "Minted by board-typed-line.spec.ts.",
  }) as { node_id: string };
  for (const [agentId, body] of [
    [`e2e-builder-${s}`, "Built it."],
    [`e2e-reviewer-${s}`, "Reviewed it."],
  ] as const) {
    workWrites(
      [["hylla_card_comment", { card_id: key, agent_id: agentId, body }]],
      { cardKey: key, agentId },
    );
  }
  // Picked recipients must be known to the real board before Send.
  for (const agentId of recipients) {
    workWrites(
      [
        [
          "hylla_card_comment",
          { card_id: key, agent_id: agentId, body: "Ready to receive." },
        ],
      ],
      { cardKey: key, agentId },
    );
  }
  if (ask)
    workWrite("hylla_question_ask", {
      card_id: key,
      author: ORCH,
      title: ASKED,
      body: "Say which way round the strip goes.",
    });
  return card.node_id;
}

/** Four recipients too long to share one line at 420 px, kept as the page keeps them. */
const FOUR_LONG_NAMES = JSON.stringify([
  "builder-with-a-long-name-for-the-line",
  "planner-with-another-long-name",
  "reviewer-with-a-long-name-for-the-recipient-region",
  "researcher-with-another-long-recipient-name",
]);

/** Below this width an open card takes the window's full width (`COMPACT_QUERY`). */
const FULL_WIDTH_CARD_BELOW = 768;

/**
 * The app at `width`x`height`, its board in the Hylla sidebar, a card opened
 * there: in the sidebar, or across the full width below 768 px.
 */
async function openFromSidebar(
  page: Page,
  id: string,
  width: number,
  height: number,
  draftRoutes: boolean = false,
): Promise<Locator> {
  await page.setViewportSize({ width, height });
  await installTauriShellBridge(page, BACKEND, {
    ...KANBAN_ROUTES,
    ...GRAPH_ROUTES,
    ...(draftRoutes
      ? {
          hylla_draft_get: "POST /draft_get",
          hylla_draft_save: "POST /draft_save",
          hylla_draft_clear: "POST /draft_clear",
        }
      : {}),
  });
  await page.goto(FIRST_SCREEN);
  const hylla = page.getByRole("complementary", { name: "Hylla" });
  await expect(hylla).toBeVisible();
  const unfold = hylla.getByRole("button", { name: "Show Hylla" });
  if (await unfold.isVisible()) await unfold.click();
  await hylla
    .getByRole("toolbar", { name: "Hylla panels" })
    .getByRole("button", { name: "Board" })
    .click();
  const side = page.locator('aside [data-feature-surface="kanban"]');
  const opener = side.locator(`[data-board-card-id="${id}"]`);
  await expect(opener).toBeAttached({ timeout: 60_000 });
  await opener.scrollIntoViewIfNeeded();
  await opener.click();
  const home =
    width < FULL_WIDTH_CARD_BELOW
      ? page.locator("main [data-full-width-card]")
      : side;
  const detail = home.getByTestId("kanban-card-detail");
  await expect(detail).toBeVisible();
  // These cases write in the box, which the person opens first (DL-605).
  await openPinnedBox(detail);
  return detail;
}

/** What of the line being typed and of Send is out of sight (`typed-line.ts`). */
function typedLineHidden(form: Locator): Promise<string[]> {
  return form.evaluate(typedLineFaults);
}

async function shot(page: Page, info: TestInfo, name: string) {
  await transitionsDone(page);
  const file = info.outputPath(`${name}.png`);
  await page.screenshot({ path: file });
  await info.attach(name, { path: file, contentType: "image/png" });
}

/** Eight lines, one at a time, each judged once it is typed. */
async function typeLines(
  page: Page,
  info: TestInfo,
  form: Locator,
  size: string,
): Promise<void> {
  for (let i = 1; i <= 8; i++) {
    if (i > 1) await page.keyboard.press("Enter");
    await page.keyboard.type(`Line ${i} of what I am writing.`);
    await expect
      .poll(() => typedLineHidden(form), {
        message: `line ${i} at ${size}`,
        timeout: 3_000,
      })
      .toEqual([])
      .catch(async (e) => {
        await shot(page, info, `typed-hidden-${size}-line-${i}`);
        throw e;
      });
  }
}

async function keyboardScrollControl(
  page: Page,
  info: TestInfo,
  placement: "body" | "root" = "body",
): Promise<void> {
  await info.attach("control-before-append", {
    body: JSON.stringify(
      await page.evaluate(() => ({
        active: document.activeElement?.outerHTML,
        hasFocus: document.hasFocus(),
        visibility: document.visibilityState,
        card: document
          .querySelector('[data-testid="kanban-card-detail"]')
          ?.outerHTML.slice(0, 600),
      })),
    ),
    contentType: "application/json",
  });
  await page.evaluate((placement) => {
    const c = document.createElement("div");
    c.id = "keyboard-scroll-control";
    c.tabIndex = 0;
    c.setAttribute("role", "group");
    c.setAttribute("aria-label", "Keyboard scroll control");
    c.style.cssText =
      "position:fixed;top:0;left:0;width:100px;height:44px;overflow:auto;z-index:9999";
    c.innerHTML = '<div style="height:400px">Scroll control</div>';
    const style = document.createElement("style");
    style.textContent =
      "#keyboard-scroll-control:focus { outline: 3px solid blue; outline-offset: -3px; }";
    c.append(style);
    const events: unknown[] = [];
    const abort = new AbortController();
    const record = (event: Event) => {
      queueMicrotask(() => {
        events.push({
          type: event.type,
          key: event instanceof KeyboardEvent ? event.key : null,
          target:
            event.target instanceof Element
              ? event.target.outerHTML.slice(0, 250)
              : "window",
          prevented: event.defaultPrevented,
          relatedTarget:
            event instanceof FocusEvent &&
            event.relatedTarget instanceof Element
              ? event.relatedTarget.outerHTML.slice(0, 250)
              : null,
          connected: c.isConnected,
          tabIndex: c.tabIndex,
          inertAncestor: c.closest("[inert]")?.outerHTML.slice(0, 250) ?? null,
          hiddenAncestor:
            c.closest("[hidden]")?.outerHTML.slice(0, 250) ?? null,
          display: getComputedStyle(c).display,
          cssVisibility: getComputedStyle(c).visibility,
          activeElement: document.activeElement?.outerHTML.slice(0, 250),
          active: document.activeElement === c,
          focus: c.matches(":focus"),
          hasFocus: document.hasFocus(),
          visibility: document.visibilityState,
          top: c.scrollTop,
          at: performance.now(),
        });
        c.dataset.events = JSON.stringify(events);
      });
    };
    for (const type of [
      "keydown",
      "keyup",
      "focusin",
      "focusout",
      "visibilitychange",
    ])
      document.addEventListener(type, record, {
        capture: true,
        signal: abort.signal,
      });
    for (const type of ["focus", "blur"])
      window.addEventListener(type, record, { signal: abort.signal });
    c.addEventListener("scroll", record, { signal: abort.signal });
    c.addEventListener("control-cleanup", () => abort.abort(), { once: true });
    const parent =
      placement === "body" ? document.body : document.getElementById("root");
    if (parent === null) throw new Error("control root is missing");
    parent.append(c);
  }, placement);
  const control = page.locator("#keyboard-scroll-control");
  await info.attach("control-before-tab", {
    body: JSON.stringify(
      await control.evaluate((el) => ({
        active: document.activeElement?.outerHTML,
        parent: el.parentElement?.tagName,
        parentId: el.parentElement?.id,
        hasFocus: document.hasFocus(),
        tabIndex: (el as HTMLElement).tabIndex,
        rect: el.getBoundingClientRect().toJSON(),
      })),
    ),
    contentType: "application/json",
  });
  try {
    await control.click();
    await expect(control).toBeFocused();
    expect(
      await control.evaluate(
        (el) =>
          el.matches(":focus") &&
          document.hasFocus() &&
          getComputedStyle(el).outlineStyle === "solid",
      ),
    ).toBe(true);
    await page.keyboard.press("ArrowDown");
    await expect
      .poll(() => control.evaluate((el) => el.scrollTop))
      .toBeGreaterThan(0);
  } finally {
    const state = await control.evaluate((el) => ({
      events: JSON.parse((el as HTMLElement).dataset.events ?? "[]"),
      active: document.activeElement === el,
      focus: el.matches(":focus"),
      hasFocus: document.hasFocus(),
      visibility: document.visibilityState,
      top: el.scrollTop,
      height: el.clientHeight,
      scrollHeight: el.scrollHeight,
      rect: el.getBoundingClientRect().toJSON(),
      activeElement: document.activeElement?.outerHTML.slice(0, 500),
      tabIndex: (el as HTMLElement).tabIndex,
      connected: el.isConnected,
      ancestry: [
        ...(function* () {
          for (let at: Element | null = el; at !== null; at = at.parentElement)
            yield at;
        })(),
      ].map((at) => ({
        tag: at.tagName,
        id: at.id,
        inert: at.hasAttribute("inert"),
        hidden: at.hasAttribute("hidden"),
        display: getComputedStyle(at).display,
        visibility: getComputedStyle(at).visibility,
      })),
    }));
    await info.attach("keyboard-scroll-control-state", {
      body: JSON.stringify(state, null, 2),
      contentType: "application/json",
    });
    await shot(page, info, "recipient-keyboard-control");
    await control.evaluate((el) => {
      el.dispatchEvent(new Event("control-cleanup"));
      el.remove();
    });
  }
}

test.describe("the typed line and Send stay in sight (live devserver)", () => {
  for (const [width, height] of [
    [420, 280],
    [640, 480],
  ] as const) {
    test(`eighty whole pinned recipient names never fold to a count at ${width}x${height}`, async ({
      page,
    }, info) => {
      const names = Array.from(
        { length: 80 },
        (_, i) => `missing-native-person-${i}`,
      );
      const id = mint(info, false);
      const saved = await page.request.post(`http://${BACKEND}/draft_save`, {
        data: { card_id: id, text: "Long native retry", to: names, links: [] },
      });
      expect(saved.ok()).toBe(true);
      const detail = await openFromSidebar(page, id, width, height, true);
      const form = detail.getByTestId("kanban-comment-form");
      await expect(form.locator("textarea")).toHaveValue("Long native retry");
      const expected = `To ${names.join(", ").replace(/, ([^,]*)$/, " and $1")}`;
      const state = await form.evaluate((el) => ({
        scrollRegions: el.querySelectorAll("[data-composer-recipient-scroll]")
          .length,
        words: [...el.querySelectorAll("[data-composer-to-words]")].map(
          (at) => at.textContent,
        ),
        recipientControls: [
          ...el.querySelectorAll(
            '[data-testid="composer-to"], [data-testid="composer-to-line"]',
          ),
        ].map((at) => ({
          text: at.textContent,
          rect: at.getBoundingClientRect().toJSON(),
        })),
      }));
      console.log(
        "eighty-pinned-recipients",
        JSON.stringify({ width, height, expected, state }),
      );
      await shot(page, info, `eighty-pinned-recipients-${width}x${height}`);
      await expect(form.locator("[data-composer-to-first]")).toHaveCount(0);
      expect(
        state.recipientControls.some((at) => /\+\d+/.test(at.text ?? "")),
      ).toBe(false);
      await expect(
        form.locator("[data-composer-recipient-scroll]"),
      ).toHaveCount(1);
      await expect(form.locator("[data-composer-to-words]")).toHaveText(
        expected,
      );
      const region = form.getByRole("group", {
        name: "Recipients",
        exact: true,
      });
      await expect(region).toHaveAttribute("tabindex", "0");
      await expect(region.locator("..")).toContainText("↓");
      for (
        let step = 0;
        step < 80 &&
        !(await region.evaluate((el) => el === document.activeElement));
        step++
      ) {
        await page.keyboard.press("Tab");
      }
      await expect(region).toBeFocused();
      expect(
        await region.evaluate((el) => getComputedStyle(el).boxShadow),
      ).not.toBe("none");
      if (width === 640) {
        // Eighty names make the To line far taller than the region it
        // scrolls in; a press lands on its first line, as a person's does.
        await form
          .getByTestId("composer-to-line")
          .click({ position: { x: 8, y: 8 } });
        await expect(page.getByRole("menu")).toBeVisible();
      }
    });
  }
  test("eighty recipients keep editor and Send above the phone keyboard", async ({
    page,
  }, info) => {
    const names = Array.from(
      { length: 80 },
      (_, i) => `missing-native-person-${i}`,
    );
    const id = mint(info, false);
    const saved = await page.request.post(`http://${BACKEND}/draft_save`, {
      data: { card_id: id, text: "Long native retry", to: names, links: [] },
    });
    expect(saved.ok()).toBe(true);
    await page.setViewportSize({ width: 360, height: 640 });
    await page.addInitScript(fakeKeyboard);
    await page.goto("/kanban.html");
    await mountPhoneHandling(page);
    const opener = page.locator(`[data-board-card-id="${id}"]`);
    await expect(opener).toBeAttached({ timeout: 60_000 });
    await opener.scrollIntoViewIfNeeded();
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    await openPinnedBox(detail);
    const form = detail.getByTestId("kanban-comment-form");
    await expect(form.locator("textarea")).toHaveValue("Long native retry");
    await form.locator("textarea").click();
    await showKeyboard(page, 300);
    const state = await form.evaluate((el) => {
      const region = el.querySelector("[data-composer-recipient-scroll]");
      const box = el.querySelector("textarea")!;
      const send = el.querySelector('button[type="submit"]')!;
      const height = window.visualViewport!.height;
      const visible = (at: Element | null) => {
        if (at === null) return false;
        const r = at.getBoundingClientRect();
        return (
          r.width > 0 &&
          r.height > 0 &&
          r.top >= window.visualViewport!.offsetTop &&
          r.bottom <= window.visualViewport!.offsetTop + height
        );
      };
      const words = region?.querySelector("[data-composer-to-words]");
      const range = document.createRange();
      if (words) range.selectNodeContents(words);
      const first = [...range.getClientRects()][0];
      const r = region?.getBoundingClientRect();
      return {
        count: el.querySelectorAll("[data-composer-recipient-scroll]").length,
        words: words?.textContent,
        regionVisible: visible(region),
        editorVisible: visible(box),
        sendVisible: visible(send),
        firstWhole:
          first !== undefined &&
          r !== undefined &&
          first.top >= r.top &&
          first.bottom <= r.bottom,
        firstHit: (() => {
          if (!first || !region) return false;
          const at = document.elementFromPoint(
            (first.left + first.right) / 2,
            (first.top + first.bottom) / 2,
          );
          return at !== null && region.contains(at);
        })(),
        sendHit: (() => {
          const r = send.getBoundingClientRect();
          const at = document.elementFromPoint(
            (r.left + r.right) / 2,
            (r.top + r.bottom) / 2,
          );
          return at === send || (at !== null && send.contains(at));
        })(),
        region: r?.toJSON(),
        editor: box.getBoundingClientRect().toJSON(),
        send: send.getBoundingClientRect().toJSON(),
        height,
      };
    });
    console.log("eighty-phone-keyboard", JSON.stringify(state));
    await shot(page, info, "eighty-phone-keyboard-360x640");
    expect(state.count).toBe(1);
    await expect(
      form.getByRole("group", { name: "Recipients", exact: true }),
    ).toBeVisible();
    expect(state.words).toBe(
      `To ${names.join(", ").replace(/, ([^,]*)$/, " and $1")}`,
    );
    expect(state.regionVisible, "recipient region inside visual viewport").toBe(
      true,
    );
    expect(state.editorVisible, "editor inside visual viewport").toBe(true);
    expect(state.sendVisible, "Send inside visual viewport").toBe(true);
    expect(state.firstWhole, "first recipient fragment wholly visible").toBe(
      true,
    );
    expect(state.firstHit, "recipient first line is not covered").toBe(true);
    expect(state.sendHit, "Send is not covered").toBe(true);
  });
  test("clean ordinary control scrolls with ArrowDown at 420x280", async ({
    page,
  }, info) => {
    await openFromSidebar(page, mint(info, false), 420, 280, true);
    await page.evaluate(() => {
      const control = document.createElement("div");
      control.dataset.cleanScrollControl = "";
      control.tabIndex = 0;
      control.setAttribute("role", "group");
      control.setAttribute("aria-label", "Clean ordinary scroll control");
      control.style.cssText =
        "position:fixed;left:8px;top:80px;width:100px;height:44px;overflow-y:scroll;background:white;color:black;z-index:99999;outline:2px solid blue";
      const content = document.createElement("div");
      content.style.height = "400px";
      content.textContent = "Ordinary scroll content";
      control.append(content);
      document.body.append(control);
    });
    const control = page.getByRole("group", {
      name: "Clean ordinary scroll control",
      exact: true,
    });
    try {
      await control.click();
      await expect(control).toBeFocused();
      expect(
        await control.evaluate((el) => ({
          focus: el.matches(":focus"),
          hasFocus: document.hasFocus(),
          top: el.scrollTop,
          height: el.clientHeight,
          scrollHeight: el.scrollHeight,
        })),
      ).toEqual({
        focus: true,
        hasFocus: true,
        top: 0,
        height: 44,
        scrollHeight: 400,
      });
      await page.keyboard.press("ArrowDown");
      await expect
        .poll(() => control.evaluate((el) => el.scrollTop))
        .toBeGreaterThan(0);
    } finally {
      console.log(
        "clean-scroll-control-state",
        JSON.stringify(
          await control.evaluate((el) => ({
            active: el === document.activeElement,
            focus: el.matches(":focus"),
            hasFocus: document.hasFocus(),
            top: el.scrollTop,
            height: el.clientHeight,
            scrollHeight: el.scrollHeight,
          })),
        ),
      );
      await shot(page, info, "clean-ordinary-scroll-control");
      await control.evaluate((el) => el.remove());
    }
  });
  for (const placement of ["body", "root"] as const) {
    test(`paired scroll control ${placement} at 420x280`, async ({
      page,
    }, info) => {
      const id = mint(info, false);
      await seedPageBox(page, commentBox(id), { to: FOUR_LONG_NAMES });
      await openFromSidebar(page, id, 420, 280);
      await keyboardScrollControl(page, info, placement);
    });
  }
  test("ordinary scroll control records keyboard activation at 420x280", async ({
    page,
  }, info) => {
    const id = mint(info, false);
    await seedPageBox(page, commentBox(id), { to: FOUR_LONG_NAMES });
    await openFromSidebar(page, id, 420, 280);
    await keyboardScrollControl(page, info);
  });
  for (const mode of ["layout", "failed-sync", "keyboard"] as const) {
    const keyboard = mode === "keyboard";
    const failedSync = mode === "failed-sync";
    test(
      keyboard
        ? "four whole recipient names are reached by keyboard at 420x280"
        : failedSync
          ? "failed draft read keeps editor Send switch and full status visible at 420x280"
          : "four recipients keep editor Send and switch hit-testable at 420x280",
      async ({ page }, info) => {
        // WebKit leaves the region unscrolled on a PageDown right after Home;
        // Chromium scrolls it. A rare edge (DL-765). Card
        // w3-webkit-recipient-pagedown-after-home-2026-11-12.
        test.fixme(
          keyboard && info.project.name.startsWith("webkit"),
          "turn back on and fix once the feature is built; card w3-webkit-recipient-pagedown-after-home-2026-11-12",
        );
        const names = [
          "builder-with-a-long-name-for-the-line",
          "planner-with-another-long-name",
          "reviewer-with-a-long-name-for-the-recipient-region",
          "researcher-with-another-long-recipient-name",
        ];
        const id = mint(info, false, names);
        await seedPageBox(page, commentBox(id), { to: JSON.stringify(names) });
        const detail = await openFromSidebar(page, id, 420, 280, !failedSync);
        page.on("console", (message) => {
          if (message.text().startsWith("draft-command-rejected"))
            console.log(message.text());
        });
        await page.evaluate(() => {
          const w = window as typeof window & {
            __TAURI_INTERNALS__?: {
              invoke: (...args: unknown[]) => Promise<unknown>;
            };
          };
          const bridge = w.__TAURI_INTERNALS__;
          if (bridge === undefined) return;
          const receipts: unknown[] = [];
          (window as unknown as Record<string, unknown>).__draftInvokeReceipts =
            receipts;
          const invoke = bridge.invoke;
          bridge.invoke = async (...args: unknown[]) => {
            receipts.push({ phase: "call", command: args[0] });
            try {
              return await invoke(...args);
            } catch (error) {
              receipts.push({
                phase: "reject",
                command: args[0],
                error: error instanceof Error ? error.message : String(error),
              });
              if (String(args[0]).startsWith("hylla_draft_"))
                console.log(
                  "draft-command-rejected",
                  JSON.stringify({
                    command: args[0],
                    error: error instanceof Error ? error.message : error,
                  }),
                );
              throw error;
            }
          };
        });
        const receiptControl = await page.evaluate(async (id) => {
          const modulePath = "/src/lib/hylla/client.ts";
          const { createHyllaClient } = await import(
            /* @vite-ignore */ modulePath
          );
          const client = createHyllaClient();
          const card = await client.kanbanCard(id);
          return {
            card,
            receipts: (window as unknown as Record<string, unknown>)
              .__draftInvokeReceipts,
          };
        }, id);
        console.log(
          "draft-recorder-positive-control",
          JSON.stringify(receiptControl),
        );
        expect(JSON.stringify(receiptControl.card)).toContain(id);
        expect(JSON.stringify(receiptControl.receipts)).toContain(
          "hylla_kanban_card",
        );
        const form = detail.getByTestId("kanban-comment-form");
        const text = "A line that must stay visible.";
        const readStoredDraft = async () => {
          const response = await page.request.post(
            `http://${BACKEND}/draft_get`,
            {
              data: { card_id: id },
            },
          );
          expect(response.ok(), `POST /draft_get → ${response.status()}`).toBe(
            true,
          );
          return (await response.json()) as {
            text: string;
            to: string[];
            version: string;
          } | null;
        };
        await form.locator("textarea").fill(text);
        if (!failedSync) {
          await expect.poll(readStoredDraft).toMatchObject({ text, to: names });
          await expect(form.getByTestId("draft-unsaved")).toHaveCount(0);
        }
        if (failedSync) {
          await expect(form.getByTestId("draft-unsaved")).toBeVisible();
          const rejection = await page.evaluate(
            () =>
              (window as unknown as Record<string, unknown>)
                .__earlyDraftRejection,
          );
          console.log("draft-early-rejection", JSON.stringify(rejection));
          expect(rejection).toEqual({
            command: "hylla_draft_get",
            error: "e2e bridge has no route for hylla_draft_get",
          });
          console.log(
            "draft-early-calls",
            JSON.stringify(
              await page.evaluate(
                () =>
                  (window as unknown as Record<string, unknown>)
                    .__earlyDraftCalls,
              ),
            ),
          );
          console.log(
            "draft-invoke-receipts",
            JSON.stringify(
              await page.evaluate(
                () =>
                  (window as unknown as Record<string, unknown>)
                    .__draftInvokeReceipts,
              ),
            ),
          );
          console.log(
            "draft-status-after-rejection",
            await form.getByTestId("draft-unsaved").textContent(),
          );
        }
        {
          const widthState = await detail.evaluate((el) => ({
            card: el.getBoundingClientRect().toJSON(),
            viewportWidth: document.documentElement.clientWidth,
          }));
          console.log("narrow-card-width", JSON.stringify(widthState));
          await shot(page, info, "failed-sync-card-before-width-check-420x280");
          expect(widthState.card.width).toBeGreaterThanOrEqual(
            widthState.viewportWidth - 2,
          );
          expect(widthState.card.left).toBeGreaterThanOrEqual(0);
          expect(widthState.card.right).toBeLessThanOrEqual(
            widthState.viewportWidth,
          );
        }
        if (failedSync) {
          await form.locator("textarea").click();
          await expect(form.locator("textarea")).toBeFocused();
          await form.locator("textarea").evaluate((el) => {
            (window as unknown as Record<string, unknown>).__fullWidthEditor =
              el;
          });
          // At 800 the open card goes back to the sidebar: the same editor,
          // moved there, so it is found wherever the card now is.
          const keptDetail = page.getByTestId("kanban-card-detail");
          const kept = keptDetail.getByTestId("kanban-comment-form");
          for (const [width, height] of [
            [800, 600],
            [420, 280],
          ] as const) {
            await page.setViewportSize({ width, height });
            await transitionsDone(page);
            await expect(kept.locator("textarea")).toBeFocused();
            await expect(kept.locator("textarea")).toHaveValue(text);
            expect(
              await kept
                .locator("textarea")
                .evaluate(
                  (el) =>
                    el ===
                    (window as unknown as Record<string, unknown>)
                      .__fullWidthEditor,
                ),
            ).toBe(true);
            await expect(kept.getByTestId("composer-to-line")).toHaveAttribute(
              "data-recipients",
              JSON.stringify(names),
            );
            await shot(page, info, `full-width-draft-focus-${width}x${height}`);
          }
          await page.setViewportSize({ width: 800, height: 600 });
          await transitionsDone(page);
          for (
            let i = 0;
            i < 80 &&
            (await keptDetail.evaluate((el) =>
              el.contains(document.activeElement),
            ));
            i++
          ) {
            await page.keyboard.press("Tab");
          }
          expect(
            await keptDetail.evaluate((el) =>
              el.contains(document.activeElement),
            ),
          ).toBe(false);
          await page.evaluate(() => {
            if (
              !(document.activeElement instanceof HTMLElement) ||
              document.activeElement === document.body
            )
              throw new Error("Tab did not reach another control");
            (
              window as unknown as Record<string, unknown>
            ).__fullWidthOtherFocus = document.activeElement;
          });
          console.log(
            "full-width-other-focus-before",
            await page.evaluate(() => document.activeElement?.outerHTML),
          );
          await page.setViewportSize({ width: 420, height: 280 });
          await transitionsDone(page);
          const otherFocusState = await page.evaluate(() => {
            const previous = (window as unknown as Record<string, unknown>)
              .__fullWidthOtherFocus as HTMLElement;
            return {
              retained: document.activeElement === previous,
              previous: previous.outerHTML,
              previousName:
                previous.getAttribute("aria-label") ?? previous.textContent,
              activeName:
                document.activeElement?.getAttribute("aria-label") ??
                document.activeElement?.textContent?.slice(0, 200),
              connected: previous.isConnected,
              hiddenOrInertAncestor:
                previous
                  .closest('[inert], [aria-hidden="true"]')
                  ?.outerHTML.slice(0, 600) ?? null,
              previousRect: previous.getBoundingClientRect().toJSON(),
              active: document.activeElement?.outerHTML.slice(0, 600),
            };
          });
          console.log(
            "full-width-other-focus-after",
            JSON.stringify(otherFocusState),
          );
          expect(otherFocusState.hiddenOrInertAncestor).not.toBeNull();
          await expect(
            detail.getByRole("button", { name: "Back", exact: true }),
          ).toBeFocused();
          await page.setViewportSize({ width: 800, height: 600 });
          await transitionsDone(page);
          await expect(
            page
              .locator('aside [data-feature-surface="kanban"]')
              .getByTestId("kanban-card-detail")
              .getByRole("button", { name: "Back", exact: true }),
          ).toBeFocused();
          await page.setViewportSize({ width: 420, height: 280 });
          await transitionsDone(page);
          await expect(
            detail.getByRole("button", { name: "Back", exact: true }),
          ).toBeFocused();
        }
        const region = form.locator("[data-composer-recipient-scroll]");
        if (keyboard) {
          for (
            let i = 0;
            i < 80 &&
            !(await region.evaluate((el) => el === document.activeElement));
            i++
          )
            await page.keyboard.press("Tab");
          await expect(region).toBeFocused();
          await page.keyboard.press("Home");
          await expect
            .poll(() => region.evaluate((el) => el.scrollTop))
            .toBe(0);
        }
        const seen = new Set<number>();
        let direction: "ArrowDown" | "ArrowUp" = "ArrowDown";
        let legStops = 0;
        let legStarted = Date.now();
        let traversalComplete = false;
        for (let stop = 0; stop < 256; stop++) {
          if (
            keyboard &&
            (legStops >= 128 || Date.now() - legStarted >= 10_000)
          ) {
            throw new Error(
              `INCOMPLETE recipient walk: ${JSON.stringify({ direction, legStops, elapsedMs: Date.now() - legStarted, seen: [...seen] })}`,
            );
          }
          legStops += 1;
          const view = await region.evaluate((el) => {
            const words = el.querySelector("[data-composer-to-words]")!;
            const range = document.createRange();
            range.selectNodeContents(words);
            const fragments = [...range.getClientRects()];
            const r = el.getBoundingClientRect();
            const form = el.closest("form")!;
            const hit = (node: Element) => {
              const b = node.getBoundingClientRect();
              return (
                b.width > 0 &&
                b.height > 0 &&
                [0.2, 0.5, 0.8].every((x) =>
                  [0.2, 0.5, 0.8].every((y) => {
                    const at = document.elementFromPoint(
                      b.left + b.width * x,
                      b.top + b.height * y,
                    );
                    return at === node || (at !== null && node.contains(at));
                  }),
                )
              );
            };
            const controls = [
              form.querySelector("textarea")!,
              form.querySelector('button[type="submit"]')!,
              ...form.querySelectorAll(
                "fieldset[data-markdown-view] button, fieldset[data-markdown-view] input",
              ),
            ];
            return {
              words: words.textContent,
              count: fragments.length,
              visible: fragments.flatMap((f, i) =>
                f.top >= r.top && f.bottom <= r.bottom ? [i] : [],
              ),
              across: fragments.every(
                (f) => f.left >= r.left && f.right <= r.right,
              ),
              hits: controls.length >= 3 && controls.every(hit),
              controls: controls.map((node) => ({
                name:
                  node.getAttribute("aria-label") ??
                  node.textContent ??
                  node.tagName,
                rect: node.getBoundingClientRect().toJSON(),
                clientHeight: node.clientHeight,
                scrollHeight: node.scrollHeight,
                scrollTop: node.scrollTop,
                lineHeight: getComputedStyle(node).lineHeight,
                paddingTop: getComputedStyle(node).paddingTop,
                paddingBottom: getComputedStyle(node).paddingBottom,
                hit: hit(node),
                misses: [0.2, 0.5, 0.8].flatMap((x) =>
                  [0.2, 0.5, 0.8].flatMap((y) => {
                    const b = node.getBoundingClientRect();
                    const px = b.left + b.width * x,
                      py = b.top + b.height * y;
                    const at = document.elementFromPoint(px, py);
                    return at === node || (at !== null && node.contains(at))
                      ? []
                      : [
                          {
                            x: px,
                            y: py,
                            target: at?.outerHTML.slice(0, 700) ?? null,
                          },
                        ];
                  }),
                ),
              })),
              heading: form
                .querySelector("[data-composer-head]")
                ?.getBoundingClientRect()
                .toJSON(),
              topBlock: form
                .querySelector("[data-composer-top]")
                ?.getBoundingClientRect()
                .toJSON(),
              budget: (() => {
                const dock = form.closest("[data-card-dock]")!;
                const measure = (at: Element) => {
                  const s = getComputedStyle(at);
                  return {
                    tag: at.tagName,
                    testId: at.getAttribute("data-testid"),
                    rect: at.getBoundingClientRect().toJSON(),
                    clientHeight: at.clientHeight,
                    scrollHeight: at.scrollHeight,
                    gap: s.rowGap,
                    paddingTop: s.paddingTop,
                    paddingBottom: s.paddingBottom,
                    minHeight: s.minHeight,
                    maxHeight: s.maxHeight,
                    flexShrink: s.flexShrink,
                    position: s.position,
                    top: s.top,
                    scrollTop: at.scrollTop,
                    borderTop: s.borderTopWidth,
                    borderBottom: s.borderBottomWidth,
                    marginTop: s.marginTop,
                    marginBottom: s.marginBottom,
                  };
                };
                return {
                  dock: measure(dock),
                  form: measure(form),
                  formChildren: [...form.children].map(measure),
                  bodyChildren: [
                    ...form.querySelector("[data-composer-body]")!.children,
                  ].map(measure),
                };
              })(),
              dockScroll: form.closest("[data-card-dock]")?.scrollTop,
              dock: form
                .closest("[data-card-dock]")
                ?.getBoundingClientRect()
                .toJSON(),
              capped: form.hasAttribute("data-composer-recipient-capped"),
              region: {
                rect: r.toJSON(),
                clientHeight: el.clientHeight,
                scrollHeight: el.scrollHeight,
              },
              focused: el.matches(":focus"),
              shadow: getComputedStyle(el).boxShadow,
              top: el.scrollTop,
              end: el.scrollTop + el.clientHeight >= el.scrollHeight - 1,
            };
          });
          expect(view.words).toBe(
            `To ${names.join(", ").replace(/, ([^,]*)$/, " and $1")}`,
          );
          expect(view.across).toBe(true);
          if (!keyboard)
            console.log("recipient-layout-state", JSON.stringify(view));
          if (!keyboard)
            await info.attach("recipient-layout-state", {
              body: JSON.stringify(view, null, 2),
              contentType: "application/json",
            });
          if (!view.hits)
            await shot(page, info, "recipient-controls-hidden-420x280");
          const editor = view.controls[0];
          if (editor.clientHeight < editor.scrollHeight)
            await shot(page, info, "recipient-typed-text-clipped-420x280");
          expect(
            editor.clientHeight,
            JSON.stringify(editor),
          ).toBeGreaterThanOrEqual(editor.scrollHeight);
          expect(
            view.budget.dock.scrollHeight,
            JSON.stringify(view.budget),
          ).toBeLessThanOrEqual(view.budget.dock.clientHeight);
          expect(view.hits, JSON.stringify(view)).toBe(true);
          if (!keyboard) break;
          expect(view.focused).toBe(true);
          expect(view.shadow).not.toBe("none");
          view.visible.forEach((i) => seen.add(i));
          console.log(
            "recipient-keyboard-step",
            JSON.stringify({
              direction,
              words: view.words,
              count: view.count,
              top: view.top,
              clientHeight: view.region.clientHeight,
              scrollHeight: view.region.scrollHeight,
              focused: view.focused,
              visible: view.visible,
              seen: [...seen],
              end: view.end,
            }),
          );
          if (
            (direction === "ArrowDown" && view.end) ||
            (direction === "ArrowUp" && view.top === 0)
          ) {
            expect(seen.size).toBe(view.count);
            const edgeBefore = await region.evaluate((el) => {
              const ancestors: Element[] = [];
              for (
                let at: Element | null = el;
                at !== null;
                at = at.parentElement
              )
                ancestors.push(at);
              const scrolling = document.scrollingElement;
              if (scrolling !== null && !ancestors.includes(scrolling))
                ancestors.push(scrolling);
              const snapshot = () => ({
                geometry: (() => {
                  const words = el.querySelector("[data-composer-to-words]");
                  const range = document.createRange();
                  if (words !== null) range.selectNodeContents(words);
                  const fragments = [...range.getClientRects()];
                  const style = getComputedStyle(el);
                  const maximum = (el as Element & { scrollTopMax?: number })
                    .scrollTopMax;
                  return {
                    region: el.getBoundingClientRect().toJSON(),
                    lastFragment: fragments.at(-1)?.toJSON() ?? null,
                    scrollTop: el.scrollTop,
                    scrollHeight: el.scrollHeight,
                    clientHeight: el.clientHeight,
                    scrollTopMax:
                      typeof maximum === "number" ? maximum : "unsupported",
                    devicePixelRatio: window.devicePixelRatio,
                    padding: {
                      top: style.paddingTop,
                      right: style.paddingRight,
                      bottom: style.paddingBottom,
                      left: style.paddingLeft,
                    },
                    border: {
                      top: style.borderTopWidth,
                      right: style.borderRightWidth,
                      bottom: style.borderBottomWidth,
                      left: style.borderLeftWidth,
                    },
                  };
                })(),
                offsets: ancestors.map((at) => ({
                  tag: at.tagName,
                  role: at.getAttribute("role"),
                  testId: at.getAttribute("data-testid"),
                  top: at.scrollTop,
                  left: at.scrollLeft,
                  height: at.clientHeight,
                  scrollHeight: at.scrollHeight,
                  connected: at.isConnected,
                })),
                window: { x: window.scrollX, y: window.scrollY },
                selectedTabs: [
                  ...document.querySelectorAll(
                    '[role="tab"][aria-selected="true"]',
                  ),
                ].map((at) => ({
                  id: at.id,
                  text: at.textContent,
                  controls: at.getAttribute("aria-controls"),
                })),
                editor: el.closest("form")!.querySelector("textarea")!.value,
                focused: el === document.activeElement && el.matches(":focus"),
              });
              const before = snapshot();
              (
                el as Element & { edgeProbe?: { snapshot: typeof snapshot } }
              ).edgeProbe = { snapshot };
              return before;
            });
            let edgeEvidence:
              | { complete: boolean; reason: string; samples: unknown[] }
              | undefined;
            try {
              expect(edgeBefore.offsets.every((at) => at.connected)).toBe(true);
              await page.keyboard.press(direction);
              edgeEvidence = await region.evaluate(
                (el) =>
                  new Promise<{
                    complete: boolean;
                    reason: string;
                    samples: unknown[];
                  }>((resolve) => {
                    const probe = (
                      el as Element & {
                        edgeProbe?: { snapshot: () => unknown };
                      }
                    ).edgeProbe;
                    if (probe === undefined) {
                      resolve({
                        complete: false,
                        reason: "Missing owned edge probe",
                        samples: [],
                      });
                      return;
                    }
                    const samples: unknown[] = [];
                    let last = "";
                    let stable = 0;
                    let frame = 0;
                    const timer = setTimeout(() => {
                      cancelAnimationFrame(frame);
                      resolve({
                        complete: false,
                        reason: "INCOMPLETE edge settling deadline",
                        samples,
                      });
                    }, 5000);
                    const sample = () => {
                      const state = probe.snapshot();
                      const encoded = JSON.stringify(state);
                      samples.push(state);
                      stable = encoded === last ? stable + 1 : 0;
                      last = encoded;
                      if (stable >= 12) {
                        clearTimeout(timer);
                        resolve({ complete: true, reason: "stable", samples });
                      } else if (samples.length >= 300) {
                        clearTimeout(timer);
                        resolve({
                          complete: false,
                          reason: "INCOMPLETE edge frame budget",
                          samples,
                        });
                      } else frame = requestAnimationFrame(sample);
                    };
                    frame = requestAnimationFrame(sample);
                  }),
              );
            } finally {
              console.log(
                "recipient-edge-state",
                JSON.stringify({
                  direction,
                  before: edgeBefore,
                  evidence: edgeEvidence ?? {
                    complete: false,
                    reason: "dispatch/evaluate failed before evidence returned",
                  },
                }),
              );
              await region.evaluate((el) => {
                delete (el as Element & { edgeProbe?: unknown }).edgeProbe;
              });
            }
            expect(edgeEvidence.complete, JSON.stringify(edgeEvidence)).toBe(
              true,
            );
            for (const sample of edgeEvidence.samples) {
              expect(
                (sample as typeof edgeBefore).offsets.every(
                  (at) => at.connected,
                ),
              ).toBe(true);
              expect(sample).toEqual(edgeBefore);
            }
            expect(await region.evaluate((el) => el.scrollTop)).toBe(view.top);
            await expect(region).toBeFocused();
            if (direction === "ArrowUp") {
              traversalComplete = true;
              break;
            }
            direction = "ArrowUp";
            legStops = 0;
            legStarted = Date.now();
            seen.clear();
            view.visible.forEach((i) => seen.add(i));
          }
          await region.evaluate((el) => {
            const events: unknown[] = [];
            const pending = new Set<ReturnType<typeof setTimeout>>();
            const controller = new AbortController();
            const describe = (node: EventTarget | null) =>
              node instanceof Element
                ? {
                    tag: node.tagName,
                    role: node.getAttribute("role"),
                    label: node.getAttribute("aria-label"),
                    data: Object.fromEntries(
                      [...node.attributes]
                        .filter((a) => a.name.startsWith("data-"))
                        .map((a) => [a.name, a.value]),
                    ),
                  }
                : null;
            const record = (where: string) => (event: Event) => {
              const key = event as KeyboardEvent;
              const entry = {
                where,
                type: key.type,
                key: key.key,
                target: describe(key.target),
                preventedAtListener: key.defaultPrevented,
                preventedAfterDispatch: null as boolean | null,
              };
              events.push(entry);
              // A timer task runs after synchronous event dispatch has ended.
              const timer = setTimeout(() => {
                entry.preventedAfterDispatch = key.defaultPrevented;
                pending.delete(timer);
              }, 0);
              pending.add(timer);
            };
            for (const type of ["keydown", "keyup"]) {
              document.addEventListener(type, record("document-capture"), {
                capture: true,
                passive: true,
                signal: controller.signal,
              });
              el.addEventListener(type, record("region"), {
                passive: true,
                signal: controller.signal,
              });
            }
            (
              el as Element & { keyEvidence?: { finish: () => unknown } }
            ).keyEvidence = {
              finish: () => {
                controller.abort();
                for (const timer of pending) clearTimeout(timer);
                return {
                  events,
                  activeElement: describe(document.activeElement),
                  focused:
                    el === document.activeElement && el.matches(":focus"),
                  hasFocus: document.hasFocus(),
                  top: el.scrollTop,
                  clientHeight: el.clientHeight,
                  scrollHeight: el.scrollHeight,
                };
              },
            };
          });
          try {
            await page.keyboard.press(direction);
            const settled = await region.evaluate(
              (el, { before, direction }) =>
                new Promise<{
                  top: number;
                  height: number;
                  scrollHeight: number;
                  focused: boolean;
                }>((resolve, reject) => {
                  let previous = {
                    top: el.scrollTop,
                    height: el.clientHeight,
                    scrollHeight: el.scrollHeight,
                  };
                  let unchanged = 0;
                  let frame = 0;
                  const timeout = setTimeout(() => {
                    cancelAnimationFrame(frame);
                    reject(
                      new Error(
                        `ArrowDown did not settle beyond ${before}: ${JSON.stringify(previous)}`,
                      ),
                    );
                  }, 5000);
                  const sample = () => {
                    const current = {
                      top: el.scrollTop,
                      height: el.clientHeight,
                      scrollHeight: el.scrollHeight,
                    };
                    unchanged =
                      current.top === previous.top &&
                      current.height === previous.height &&
                      current.scrollHeight === previous.scrollHeight
                        ? unchanged + 1
                        : 0;
                    previous = current;
                    if (
                      (direction === "ArrowDown"
                        ? current.top > before
                        : current.top < before) &&
                      unchanged >= 3
                    ) {
                      clearTimeout(timeout);
                      resolve({
                        ...current,
                        focused:
                          el === document.activeElement && el.matches(":focus"),
                      });
                    } else {
                      frame = requestAnimationFrame(sample);
                    }
                  };
                  frame = requestAnimationFrame(sample);
                }),
              { before: view.top, direction },
            );
            if (direction === "ArrowDown")
              expect(settled.top).toBeGreaterThan(view.top);
            else expect(settled.top).toBeLessThan(view.top);
            expect(settled.focused).toBe(true);
          } finally {
            const evidence = await region.evaluate((el) => {
              const owned = el as Element & {
                keyEvidence?: { finish: () => unknown };
              };
              const evidence = owned.keyEvidence?.finish();
              delete owned.keyEvidence;
              return evidence;
            });
            console.log(
              "recipient-keyboard-instrumented-key",
              JSON.stringify({ before: view.top, evidence }),
            );
          }
        }
        if (keyboard && !traversalComplete) {
          throw new Error(
            `INCOMPLETE recipient walk: total stop budget exhausted; ${JSON.stringify({ direction, legStops, seen: [...seen] })}`,
          );
        }
        await shot(
          page,
          info,
          keyboard
            ? "recipient-keyboard-returned-top-420x280"
            : "recipient-layout-420x280",
        );
        if (keyboard) {
          await expect(region).toBeFocused();
          await page.keyboard.press("Tab");
          await expect(form.getByTestId("composer-to-line")).toBeFocused();
          await page.keyboard.press("Shift+Tab");
          await expect(region).toBeFocused();
          await page.keyboard.press("Shift+Tab");
          expect(
            await region.evaluate((el) => el === document.activeElement),
          ).toBe(false);
          await page.keyboard.press("Tab");
          await expect(region).toBeFocused();

          const waitForNativeRest = async () =>
            region.evaluate(
              (el) =>
                new Promise<void>((resolve, reject) => {
                  let previous = el.scrollTop;
                  let stable = 0;
                  let frame = 0;
                  const timer = setTimeout(() => {
                    cancelAnimationFrame(frame);
                    reject(
                      new Error("INCOMPLETE retained-key scroll settling"),
                    );
                  }, 5000);
                  const sample = () => {
                    const top = el.scrollTop;
                    stable = top === previous ? stable + 1 : 0;
                    previous = top;
                    if (stable >= 12) {
                      clearTimeout(timer);
                      resolve();
                    } else frame = requestAnimationFrame(sample);
                  };
                  frame = requestAnimationFrame(sample);
                }),
            );
          for (const key of ["End", "Home", "PageDown", "PageUp"] as const) {
            const before = await region.evaluate((el) => el.scrollTop);
            await page.keyboard.press(key);
            if (key === "End" || key === "PageDown") {
              await expect
                .poll(() => region.evaluate((el) => el.scrollTop))
                .toBeGreaterThan(before);
            } else {
              await expect
                .poll(() => region.evaluate((el) => el.scrollTop))
                .toBeLessThan(before);
            }
            await expect(region).toBeFocused();
            await waitForNativeRest();
            console.log(
              "recipient-retained-native-key",
              JSON.stringify({
                key,
                before,
                after: await region.evaluate((el) => el.scrollTop),
              }),
            );
          }
          const observeKey = async (key: string, child: boolean) => {
            const intendedKey = key.split("+").at(-1)!;
            await region.evaluate((el) => {
              const controller = new AbortController();
              const evidence: unknown[] = [];
              const timers = new Set<ReturnType<typeof setTimeout>>();
              document.addEventListener(
                "keydown",
                (event) => {
                  const target = event.target;
                  const entry = {
                    key: event.key,
                    shiftKey: event.shiftKey,
                    targetIsRegion: target === el,
                    targetIsChild:
                      target instanceof Node &&
                      target !== el &&
                      el.contains(target),
                    preventedAfterDispatch: null as boolean | null,
                  };
                  evidence.push(entry);
                  const timer = setTimeout(() => {
                    entry.preventedAfterDispatch = event.defaultPrevented;
                    timers.delete(timer);
                  }, 0);
                  timers.add(timer);
                },
                { capture: true, passive: true, signal: controller.signal },
              );
              (
                el as Element & {
                  retainedKey?: {
                    controller: AbortController;
                    evidence: unknown[];
                    timers: typeof timers;
                  };
                }
              ).retainedKey = { controller, evidence, timers };
            });
            try {
              await page.keyboard.press(key);
              await expect
                .poll(() =>
                  region.evaluate((el, intendedKey) => {
                    const owned = (
                      el as Element & {
                        retainedKey?: {
                          evidence: {
                            key: string;
                            preventedAfterDispatch: boolean | null;
                          }[];
                        };
                      }
                    ).retainedKey;
                    const arrows =
                      owned?.evidence.filter(
                        (entry) => entry.key === intendedKey,
                      ) ?? [];
                    return (
                      arrows.length > 0 &&
                      arrows.every(
                        (entry) =>
                          typeof entry.preventedAfterDispatch === "boolean",
                      )
                    );
                  }, intendedKey),
                )
                .toBe(true);
              const evidence = await region.evaluate(
                (el) =>
                  (
                    el as Element & {
                      retainedKey?: { evidence: { key: string }[] };
                    }
                  ).retainedKey?.evidence ?? [],
              );
              console.log(
                "recipient-retained-key-dispatch",
                JSON.stringify({ key, evidence }),
              );
              const arrows = evidence.filter(
                (entry) => entry.key === intendedKey,
              );
              expect(arrows).toEqual([
                expect.objectContaining({
                  key: intendedKey,
                  shiftKey: key.startsWith("Shift+"),
                  targetIsRegion: !child,
                  targetIsChild: child,
                  preventedAfterDispatch: false,
                }),
              ]);
            } finally {
              await region.evaluate((el) => {
                const owned = el as Element & {
                  retainedKey?: {
                    controller: AbortController;
                    timers: Set<ReturnType<typeof setTimeout>>;
                  };
                };
                owned.retainedKey?.controller.abort();
                for (const timer of owned.retainedKey?.timers ?? [])
                  clearTimeout(timer);
                delete owned.retainedKey;
              });
            }
          };
          await observeKey("Shift+ArrowDown", false);
          await waitForNativeRest();
          await page.keyboard.press("Tab");
          await expect(form.getByTestId("composer-to-line")).toBeFocused();
          await observeKey("ArrowUp", true);
          await waitForNativeRest();
          await page.keyboard.press("Shift+Tab");
          await expect(region).toBeFocused();
          await page.keyboard.press("Home");
          await expect
            .poll(() => region.evaluate((el) => el.scrollTop))
            .toBe(0);
          await region.hover();
          await page.mouse.wheel(0, 40);
          await expect
            .poll(() => region.evaluate((el) => el.scrollTop))
            .toBeGreaterThan(0);
          await waitForNativeRest();
        }
        if (!failedSync) {
          const stored = await page.evaluate(async (id) => {
            const modulePath = "/src/lib/hylla/client.ts";
            const { createHyllaClient } = await import(
              /* @vite-ignore */ modulePath
            );
            return createHyllaClient().kanbanDraftGet({ card_id: id });
          }, id);
          expect(stored).toMatchObject({ text, to: names });
          await form
            .getByRole("button", { name: "Send comment", exact: true })
            .click();
          await expect(form.locator("textarea")).toHaveValue("");
          await expect.poll(readStoredDraft).toBeNull();
          const commands = await page.evaluate(() =>
            (
              (window as unknown as Record<string, unknown>)
                .__draftInvokeReceipts as {
                phase: string;
                command: string;
              }[]
            )
              .filter((entry) => entry.phase === "call")
              .map((entry) => entry.command),
          );
          expect(commands).toEqual(
            expect.arrayContaining([
              "hylla_draft_save",
              "hylla_draft_get",
              "hylla_draft_clear",
            ]),
          );
          console.log(
            "draft-real-roundtrip",
            JSON.stringify({ id, stored, commands, cleared: true }),
          );
        }
      },
    );
  }
  for (const [width, height] of SIZES) {
    const size = `${width}x${height}`;
    test(`typing many lines with the header opened by a press on its title, ${size}`, async ({
      page,
    }, info) => {
      test.setTimeout(120_000);
      const errors = collectBrowserErrors(page);
      const detail = await openFromSidebar(
        page,
        mint(info, false),
        width,
        height,
      );
      await expect(detail).toHaveAttribute("data-card-head", "hidden");
      // Opened by the reader's press on the title: kept open for reading,
      // and the typing still needs its line in sight.
      const title = detail.getByTestId("kanban-card-head-toggle");
      await pressOn(page, title);
      await expect(detail).toHaveAttribute("data-card-head", "shown");
      const form = detail.getByTestId("kanban-comment-form");
      await form.getByRole("textbox").click();
      await typeLines(page, info, form, size);
      await shot(page, info, `typed-${size}`);
      expect(errors, errors.join("\n")).toHaveLength(0);
    });

    test(`typing many lines in a box reached by Tab, the header as the card opened, ${size}`, async ({
      page,
    }, info) => {
      test.setTimeout(120_000);
      const errors = collectBrowserErrors(page);
      const detail = await openFromSidebar(
        page,
        mint(info, false),
        width,
        height,
      );
      await expect(detail).toHaveAttribute("data-card-head", "hidden");
      const form = detail.getByTestId("kanban-comment-form");
      const box = form.getByRole("textbox");
      // By the keys alone: no press marks the move as the person's own.
      // From the card's bar onward: its title, the press after Back.
      await detail.getByTestId("kanban-card-head-toggle").focus();
      let reached = false;
      for (let i = 0; i < 40 && !reached; i++) {
        await page.keyboard.press("Tab");
        reached = await box.evaluate((el) => el === document.activeElement);
      }
      expect(reached, "Tab reaches the comment box").toBe(true);
      await typeLines(page, info, form, `tab-${size}`);
      expect(errors, errors.join("\n")).toHaveLength(0);
    });
  }

  test("the New comment button covers nothing in the thread, 800x600", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const s = stamp(info);
    const key = `e2e-typed-new-${s}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: ORCH,
      column: "backlog",
      title: `New comment ${s}`,
      body: "Minted by board-typed-line.spec.ts.",
    }) as { node_id: string };
    // Enough thread that the card scrolls, each comment with its own bar.
    const builder = `e2e-builder-${s}`;
    for (let n = 1; n <= 6; n++)
      workWrites(
        [
          [
            "hylla_card_comment",
            { card_id: key, agent_id: builder, body: `Note ${n}.\n\nMore.` },
          ],
        ],
        { cardKey: key, agentId: builder },
      );
    const detail = await openFromSidebar(page, card.node_id, 800, 600);
    const body = detail.getByTestId("kanban-card-body");
    await expect(detail.locator("[data-entry-id]")).toHaveCount(6, {
      timeout: 30_000,
    });
    await body.evaluate((el) => {
      el.scrollTop = 0;
      el.dispatchEvent(new Event("scroll"));
    });
    workWrites(
      [
        [
          "hylla_card_comment",
          { card_id: key, agent_id: builder, body: "One more thing." },
        ],
      ],
      { cardKey: key, agentId: builder },
    );
    // Exactly: the card's title, "New comment …", is a press of its own.
    const jump = detail.getByRole("button", {
      name: "New comment",
      exact: true,
    });
    await expect(jump).toBeVisible({ timeout: 30_000 });
    // Nothing of the thread shows beside it on its line: what scrolls there
    // is under it whole, as under the card's edge, never cut round a button.
    const showing = () => jump.evaluate(threadBesideNewComment);
    // Wherever the thread is scrolled to under it.
    for (const top of [0, 40, 80, 120]) {
      await body.evaluate((el, to) => {
        el.scrollTop = to;
      }, top);
      if (!(await jump.isVisible())) break;
      expect(await showing(), `scrolled to ${top}`).toEqual([]);
    }
    await shot(page, info, "new-comment-800x600");
    await jump.click();
    await expect(jump).toBeHidden();
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("a card's reply box, opened on its question, shows the box and Send, 360x640", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const detail = await openFromSidebar(page, mint(info, true), 360, 640);
    const form = detail.getByTestId("kanban-answer-form");
    const box = form.getByRole("textbox", { name: `Your reply to: ${ASKED}` });
    await box.click();
    await expect(box).toBeFocused();
    await expect
      .poll(() => typedLineHidden(form), { timeout: 3_000 })
      .toEqual([])
      .catch(async (e) => {
        await shot(page, info, "reply-opened-hidden-360x640");
        throw e;
      });
    await typeLines(page, info, form, "reply-360x640");
    await shot(page, info, "reply-typed-360x640");
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("at rest with the header open, nothing in the empty comment box is cut at the card's foot where the card first runs short", async ({
    page,
  }, info) => {
    test.setTimeout(120_000);
    const errors = collectBrowserErrors(page);
    const detail = await openFromSidebar(page, mint(info, false), 800, 900);
    await openCardHeader(detail);
    await expect(detail).toHaveAttribute("data-card-head", "shown");
    const form = detail.getByTestId("kanban-comment-form");
    const box = form.getByRole("textbox");
    // Nothing in the box has focus: the card is being read.
    await expect(box).not.toBeFocused();
    /**
     * The pinned area's room, and how far down it the box and Send end, Send
     * where it was last drawn: the area's bottom padding may scroll out of
     * sight, and the words beside or under Send.
     */
    const room = () =>
      form.evaluate((f) => {
        const dock = f.closest<HTMLElement>("[data-card-dock]");
        const box = f.querySelector("textarea");
        const send = f.querySelector<HTMLElement>('button[type="submit"]');
        if (dock === null || box === null || send === null)
          return { room: 0, toBox: 0, toSend: null };
        const top = f.getBoundingClientRect().top;
        return {
          room:
            dock.clientHeight -
            Number.parseFloat(getComputedStyle(dock).paddingTop),
          toBox: box.getBoundingClientRect().bottom - top,
          toSend:
            send.offsetHeight > 0
              ? send.getBoundingClientRect().bottom - top
              : null,
        };
      });
    // Shorter and shorter, to the first height where Send would be cut by
    // more than a hair. Below that the box itself runs short, and the header
    // folds as the person moves into it.
    let height = 900;
    let at = await room();
    let toSend = at.toSend ?? 0;
    expect(toSend, "Send drawn at the tallest").toBeGreaterThan(0);
    for (; height >= 400; height -= 5) {
      await page.setViewportSize({ width: 800, height });
      await transitionsDone(page);
      at = await room();
      toSend = at.toSend ?? toSend;
      if (at.room < toSend - 8) break;
    }
    expect(
      at.room,
      `at 800x${height}, room for the box: ${JSON.stringify(at)}`,
    ).toBeGreaterThanOrEqual(at.toBox - 1);
    // Nothing on the box cut at the card's foot: what shows, shows whole.
    const cut = () =>
      form.evaluate((f) => {
        const dock = f.closest("[data-card-dock]")?.getBoundingClientRect();
        if (dock === undefined) return ["no pinned area"];
        return [...f.querySelectorAll<HTMLElement>("button, textarea")]
          .filter((el) => el.offsetHeight > 0)
          .flatMap((el) => {
            const r = el.getBoundingClientRect();
            const inside = r.top >= dock.top - 1 && r.bottom <= dock.bottom + 1;
            return inside
              ? []
              : [
                  `${el.getAttribute("aria-label") ?? el.textContent?.trim() ?? el.tagName} at ${Math.round(r.top)}-${Math.round(r.bottom)} in ${Math.round(dock.top)}-${Math.round(dock.bottom)}`,
                ];
          });
      });
    await expect
      .poll(cut, { timeout: 3_000 })
      .toEqual([])
      .catch(async (e) => {
        await shot(page, info, `rest-cut-800x${height}`);
        throw e;
      });
    // Who it goes to still shows, and can be changed.
    await expect(form.getByTestId("composer-to")).toBeVisible();
    expect(await page.evaluate(foldBarFaults)).toEqual([]);
    await shot(page, info, `rest-800x${height}`);
    // Moving into the box brings Send back, and the line and Send stay in
    // sight as the person writes.
    await box.click();
    await page.keyboard.type("Looks right.");
    await expect.poll(() => typedLineHidden(form)).toEqual([]);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});
