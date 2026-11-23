import { writeFile } from "node:fs/promises";
import seedBoard from "../../../fixtures/e2e-seed-board.json" with {
  type: "json",
};
import { AxeBuilder } from "./a11y-scan";
import { BACKEND_URL } from "./backend";
import { boardTile } from "./board-tile";
import { openPinnedBox } from "./card-box";
import { collectBrowserErrors } from "./console-collectors";
import {
  fakeKeyboard,
  mountPhoneHandling,
  showKeyboard,
} from "./fake-keyboard";
import { ownedLongCard } from "./owned-long-card";
import { expect, type Page, type TestInfo, test } from "./protocol-capture";
import {
  installTauriShellBridge,
  KANBAN_ROUTES,
  SHIPPED_DEFAULTS_ROUTES,
  seededStoreWrites,
} from "./tauri-shell-bridge";
import {
  type ConnectedSession,
  connectSession,
  settingsSet,
  workWrite,
  workWrites,
} from "./work-writes";

/**
 * Replying to a board question against the LIVE devserver: the
 * card's header gives its room to the thread while a reply is typed in the box
 * pinned under it, Delete sits away from Back and asks first, and a column
 * shows its declared words, never its id.
 *
 * The keyboard is a stand-in (`fake-keyboard.ts` says what it cannot show).
 *
 * The long question uses the declared fixture for this project's size.
 * Each reply-writing case owns its card so parallel drafts cannot collide.
 */

const KANBAN_URL = "/kanban.html";
const HEADLINE = "Which way should long board questions be shown?";

// TEMPORARY: remove with card 8b9a42cd-4bca-4a79-af0f-e3234bce09ed.
// Keep the native report visible without relaxing the layout checks.
function expectBrowserErrors(
  errors: readonly string[],
  testInfo: TestInfo,
  checkpoint = "browser errors",
) {
  // The config's Desktop Safari device sets defaultBrowserType, not browserName.
  const webkit =
    testInfo.project.use.browserName === "webkit" ||
    (testInfo.project.use.browserName === undefined &&
      ["webkit-375x667", "webkit-768x1024", "webkit-1280x800"].includes(
        testInfo.project.name,
      ));
  const allowed = webkit
    ? "ResizeObserver loop completed with undelivered notifications."
    : undefined;
  const unexpected = errors.filter((error) => error !== allowed);
  if (allowed !== undefined) {
    const type = "temporary-resize-observer-allowance";
    const description = `project=${testInfo.project.name}; cumulative count=${errors.length - unexpected.length}; removal card=8b9a42cd-4bca-4a79-af0f-e3234bce09ed`;
    const annotation = testInfo.annotations.find((item) => item.type === type);
    if (annotation) annotation.description = description;
    else testInfo.annotations.push({ type, description });
  }
  expect(
    unexpected,
    `${checkpoint}; raw browser errors:\n${errors.join("\n")}`,
  ).toEqual([]);
}

interface FreeCard {
  id: string;
  title: string;
  column: string;
  questions: { answers: unknown[] }[];
}

async function board(page: Page): Promise<{
  columns: { name: string; label: string | null }[];
  free_cards: FreeCard[];
}> {
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
  return res.json();
}

async function longCard(
  page: Page,
  testInfo: TestInfo,
  fixedCase: string,
): Promise<FreeCard> {
  return ownedLongCard(page, testInfo, "header", fixedCase);
}

/**
 * Opens the card, then its pinned box, as the person does: a card opens with
 * nothing open on it (DL-605 item 3). The person then moves into the box.
 */
async function open(
  page: Page,
  card: FreeCard,
  phone: boolean,
  readQuestion = false,
) {
  if (phone) await page.addInitScript(fakeKeyboard);
  await page.goto(KANBAN_URL);
  const opener = await boardTile(page, card.id, { column: card.column });
  await expect(opener).toBeVisible();
  await opener.click();
  if (phone) await mountPhoneHandling(page);
  const detail = page.getByTestId("kanban-card-detail");
  const question = detail.getByRole("listitem", { name: HEADLINE });
  const box = detail.getByRole("textbox", {
    name: `Your reply to: ${HEADLINE}`,
  });
  await expect(detail).toHaveAttribute("data-card-head", "hidden");
  // A card with comments opens on the last comment. Read the question before
  // opening its reply box, rather than treating that scroll as lost room.
  if (readQuestion) await question.scrollIntoViewIfNeeded();
  await openPinnedBox(detail);
  await box.click();
  await expect(box).toBeFocused();
  return { detail, question, box };
}

/**
 * Runs `body` as a named step and prints when it began and how long it took.
 * The first test of a run pays one-time cold costs (a first serve, a first
 * Vite compile of a page, a first board read), and a timeout alone does not
 * say which stage held the time; these lines in the run's log do. The trace
 * holds the same steps with their timings.
 */
function stepClock(testInfo: TestInfo) {
  const start = performance.now();
  const tag = `[board-answer-header ${testInfo.project.name} try ${testInfo.retry}]`;
  return async <T>(title: string, body: () => Promise<T>): Promise<T> =>
    test.step(title, async () => {
      const begun = performance.now();
      console.info(`${tag} ${title}: began at +${Math.round(begun - start)}ms`);
      try {
        return await body();
      } finally {
        console.info(
          `${tag} ${title}: ended after ${Math.round(performance.now() - begun)}ms`,
        );
      }
    });
}

/** Where the header, the question and the pinned reply box sit on screen. */
async function layout(page: Page) {
  return page.evaluate(() => {
    const panel = document.querySelector<HTMLElement>(
      '[data-testid="kanban-card-detail"]',
    );
    const header = panel?.querySelector('[data-slot="card-header"]');
    const body = panel?.querySelector('[data-testid="kanban-card-body"]');
    const form = panel?.querySelector('[data-testid="kanban-answer-form"]');
    const headline = body?.querySelector("[data-question-id] h3");
    // The card's one bar starts with Back (DL-607).
    const back = panel?.querySelector('[data-testid="kanban-card-back"]');
    if (!panel || !header || !body || !form || !headline || !back)
      throw new Error("the card panel is not laid out");
    const vv = window.visualViewport;
    const keyboardTop = vv ? vv.offsetTop + vv.height : window.innerHeight;
    const h = headline.getBoundingClientRect();
    const f = form.getBoundingClientRect();
    const b = body.getBoundingClientRect();
    // Send, not the form's end: this desktop page wraps a shortcut line under
    // Send, which the phone build, with no keys to name, never renders.
    const send = form.querySelector('[type="submit"]')?.getBoundingClientRect();
    const hit = document.elementFromPoint(
      h.left + Math.min(h.width, 40) / 2,
      h.top + h.height / 2,
    );
    return {
      parts: Object.fromEntries(
        [
          ["panel", panel],
          ["composerHead", form.querySelector("[data-composer-head]")],
          ["textarea", form.querySelector("textarea")],
          ["sendRow", form.querySelector("[data-composer-send-row]")],
          ["placementReason", form.querySelector("[data-add-files-why]")],
          ["dock", form.closest("[data-card-dock]")],
        ].map(([name, element]) => {
          const node = element as Element | null;
          const rect = node?.getBoundingClientRect();
          return [
            name,
            rect
              ? { top: rect.top, bottom: rect.bottom, height: rect.height }
              : null,
          ];
        }),
      ),
      head: panel.dataset.cardHead ?? null,
      headerPx: header.getBoundingClientRect().height,
      bodyTop: b.top,
      bodyBottom: b.bottom,
      scrollTop: body.scrollTop,
      scrollable: body.scrollHeight - body.clientHeight,
      formTop: f.top,
      formBottom: f.bottom,
      sendBottom: send?.bottom ?? f.bottom,
      // Pinned under the thread: outside its scroller and below it, never
      // laid over it.
      formUnderThread:
        !body.contains(form) &&
        f.top >= b.bottom - 0.5 &&
        !["sticky", "fixed", "absolute"].includes(
          getComputedStyle(form).position,
        ),
      headlineTop: h.top,
      headlineBottom: h.bottom,
      headlineOnTop: hit === headline || headline.contains(hit),
      keyboardTop,
      // Back is drawn in the bar, folded or open.
      backShown: (() => {
        const h = header.getBoundingClientRect();
        const k = back.getBoundingClientRect();
        return (
          h.height > 1 && k.top >= h.top - 0.5 && k.bottom <= h.bottom + 0.5
        );
      })(),
    };
  });
}

/**
 * The question's first line wholly on screen in the thread, and the pinned
 * box and its Send under the thread, above the keyboard.
 */
function questionReadable(at: Awaited<ReturnType<typeof layout>>): string {
  const where = JSON.stringify(at);
  const shownBottom = Math.min(at.bodyBottom, at.keyboardTop);
  if (!at.formUnderThread)
    return `the reply box is not pinned under the thread: ${where}`;
  if (at.sendBottom > at.keyboardTop + 0.5)
    return `the reply box runs under the keyboard: ${where}`;
  if (at.headlineTop < at.bodyTop - 0.5)
    return `the question is cut off above: ${where}`;
  if (at.headlineBottom > shownBottom + 0.5)
    return `the question is cut off below: ${where}`;
  if (!at.headlineOnTop) return `something covers the question: ${where}`;
  return "readable";
}

/**
 * A wheel turn over the thread, as a finger drag is on the phone. It turns
 * from a point with no control under it: a details button opens its popover
 * on hover, and the open popover then takes the wheel.
 */
async function wheel(page: Page, dy: number): Promise<void> {
  const body = page.getByTestId("kanban-card-body");
  const at = await body.evaluate((el) => {
    const CONTROL =
      'a, button, input, select, summary, textarea, [role="button"], [role="link"], [aria-haspopup]';
    const r = el.getBoundingClientRect();
    for (let y = r.top + 40; y < r.bottom - 4; y += 8) {
      for (const x of [r.left + 4, r.left + r.width / 2, r.right - 8]) {
        const hit = document.elementFromPoint(x, y);
        if (hit === null || !el.contains(hit)) continue;
        let control = false;
        for (let n: Element | null = hit; n !== null && n !== el; ) {
          if (n.matches(CONTROL)) control = true;
          n = n.parentElement;
        }
        if (!control) return { x, y };
      }
    }
    return null;
  });
  if (at === null)
    throw new Error("no point in the card body without a control under it");
  await page.mouse.move(at.x, at.y);
  await page.mouse.wheel(0, dy);
}

const PHONES = [
  // An iPhone 14/15/16: keys, suggestions and the form bar are about 336 pt.
  { name: "390x844", width: 390, height: 844, keyboard: 336 },
  // An iPhone SE: about 304 pt.
  { name: "375x667", width: 375, height: 667, keyboard: 304 },
];

test.describe("answering a board question (live devserver)", () => {
  /**
   * The sessions a case holds so the pickers offer their names, ended once
   * the case is over, whether it passed or not.
   */
  const held: ConnectedSession[] = [];
  test.afterEach(async () => {
    await Promise.all(held.splice(0).map((s) => s.end()));
  });

  /**
   * `length` lowercase letters no other case, project or retry shares, for a
   * name only this case holds.
   */
  function caseLetters(testInfo: TestInfo, length: number): string {
    let h = 0;
    for (const c of `${testInfo.project.name}-${testInfo.testId}-${testInfo.retry}-${Date.now()}`)
      h = (h * 31 + c.charCodeAt(0)) >>> 0;
    return Array.from({ length }, (_, i) =>
      String.fromCharCode(97 + (Math.floor(h / 26 ** i) % 26)),
    ).join("");
  }

  /** Holds each of `names` as a live session until the case is over. */
  async function hold(names: readonly string[]): Promise<void> {
    // A session connects only on a board that declares how its channel polls.
    settingsSet("board.channel", { poll_interval_ms: 200 });
    for (const name of names) held.push(await connectSession(name));
  }

  const metadataCases = [
    {
      fixture: "distinct native fixture",
      height: 600,
      zoom: 1,
      overflow: false,
    },
    {
      fixture: "duplicate-words control",
      height: 600,
      zoom: 1,
      overflow: false,
    },
    {
      fixture: "distinct native fixture; short 800x480 at 150% layout",
      height: 480,
      zoom: 1.5,
      overflow: true,
    },
    {
      fixture:
        "distinct native fixture; open note resizes 533x320 to 800x600 and back",
      height: 320,
      zoom: 1,
      overflow: true,
    },
    {
      fixture: "entropy placement; open note resizes with an unsent draft",
      height: 320,
      zoom: 1,
      overflow: true,
    },
    {
      fixture:
        "entropy dismissal; metadata and title controls with an unsent draft",
      height: 320,
      zoom: 1,
      overflow: true,
    },
  ] as const;
  for (const { fixture, height, zoom, overflow } of metadataCases) {
    test(`${fixture.startsWith("entropy placement") ? "question metadata survives interrupted hover, resize and copy failure with an unsent draft" : fixture.startsWith("entropy dismissal") ? "question metadata dismissal, keyboard copy and title toggles retain an unsent draft" : fixture.includes("open note resizes") ? "question metadata stays open and usable through viewport resize" : "question metadata hover stays clear of the card title of a card opened from a narrow sidebar"}: ${fixture}`, async ({
      page: settingsPage,
    }, testInfo) => {
      test.skip(
        !["desktop-1280x800", "webkit-1280x800"].includes(
          testInfo.project.name,
        ),
        "one desktop project per engine; each case sets its own layout viewport",
      );
      // Widening across 768 px moves the open card's host and closes the
      // note. Card note-closes-on-resize-across-768-2026-11-04.
      test.fixme(
        fixture.includes("open note resizes"),
        "turn back on and fix once the feature is built; card note-closes-on-resize-across-768-2026-11-04",
      );
      // Match zoom.spec.ts: CSS viewport reflow, not native webview zoom.
      // The browser bridge does not apply the desktop's page-zoom command.
      const entropy = fixture.startsWith("entropy");
      const entropyPlacement = fixture.startsWith("entropy placement");
      const entropyDismissal = fixture.startsWith("entropy dismissal");
      const dynamicResize = fixture.includes("open note resizes");
      const viewport = {
        width: dynamicResize || entropyDismissal ? 533 : Math.round(800 / zoom),
        height: Math.round(height / zoom),
      };
      await settingsPage.setViewportSize(viewport);
      // Cases sharing height and zoom run at once in other workers, so the
      // clock alone can repeat; testId (hex, unique per case, project and
      // repeat) keeps each card its own.
      const key = `e2e-header-tip-${testInfo.project.name}-${height}-${zoom}-${testInfo.testId}-${testInfo.retry}-${Date.now().toString(36)}`;
      const distinct = fixture !== "duplicate-words control";
      // The dismissal case types where the reply's "To" row, with its long
      // name on it, leaves the typed line and Send no room under an open
      // header. The row names the card's author only while a session holds
      // that name, and one session holds a name at a time, so the case holds
      // an author of its own, as long as the shared one.
      const author = entropyDismissal
        ? `e2e-metadata-scroll-accessibility-review-${caseLetters(testInfo, 12)}`
        : overflow
          ? "e2e-metadata-scroll-accessibility-review-orchestrator"
          : distinct
            ? "realapp-orchestrator"
            : "e2e-orchestrator";
      const title = distinct
        ? "Real app header"
        : "Choose the board question layout";
      const body = distinct
        ? "Plain text."
        : "Keep the card title readable while its question details are open.";
      const questionTitle = distinct ? "Fold the header?" : title;
      const questionBody = distinct
        ? "Asked by the real-app board test."
        : body;
      const step = stepClock(testInfo);
      if (entropyDismissal) await hold([author]);
      const { made, asked } = await step(
        "write the card and its question through hylla serve",
        async () => ({
          made: workWrite("hylla_card_create", {
            card_id: key,
            author,
            column: "backlog",
            title,
            body,
          }) as { node_id: string },
          asked: workWrite("hylla_question_ask", {
            card_id: key,
            author,
            title: questionTitle,
            body: questionBody,
          }) as { node_id: string },
        }),
      );
      const backend = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
      const routes = { ...KANBAN_ROUTES, ...SHIPPED_DEFAULTS_ROUTES };
      const settings = await step(
        "load settings.html and choose Dark",
        async () => {
          await installTauriShellBridge(settingsPage, backend, routes, {
            store: "settings",
            entries: [],
          });
          // Use the declared Appearance control, not injected classes or colours.
          await settingsPage.goto("/settings.html");
          await settingsPage
            .getByRole("tab", { name: "General", exact: true })
            .click();
          await settingsPage
            .getByRole("button", { name: "Dark", exact: true })
            .click();
          await expect
            .poll(
              async () =>
                (await seededStoreWrites(settingsPage)).some(
                  ({ key, value }) => key === "theme" && value === "dark",
                ),
              {
                message:
                  "Appearance must write theme=dark before leaving settings",
              },
            )
            .toBe(true);
          await expect(settingsPage.locator("html")).toHaveClass(
            /(^|\s)dark(\s|$)/,
          );
          const written = new Map(
            (await seededStoreWrites(settingsPage)).map(
              ({ key, value }) => [key, value] as const,
            ),
          );
          expect(written.get("theme")).toBe("dark");
          return written;
        },
      );
      // Native settings durability is unproven: the bridge holds each
      // document's store in memory, so only captured UI writes seed the next
      // document.
      const page = await settingsPage.context().newPage();
      const sidebar = page.getByRole("complementary", {
        name: "Hylla",
        exact: true,
      });
      await step("load / in the dark theme", async () => {
        await page.setViewportSize(viewport);
        await installTauriShellBridge(page, backend, routes, {
          store: "settings",
          entries: [...settings],
        });
        await settingsPage.close();
        // Copy is an external browser boundary; never touch the host clipboard.
        await page.addInitScript(() => {
          Object.defineProperty(navigator, "clipboard", {
            configurable: true,
            value: {
              writeText: async (text: string) => {
                if (
                  (window as unknown as { __metadataCopyRefused?: boolean })
                    .__metadataCopyRefused
                ) {
                  throw new Error("Isolated clipboard refused the copy");
                }
                Object.assign(window, { __metadataCopied: text });
              },
            },
          });
        });
        if (entropyPlacement) await page.clock.install();
        await page.goto("/");
        await expect(page.locator("html")).toHaveClass(/(^|\s)dark(\s|$)/);
        await expect(sidebar).toBeVisible();
      });
      await step(
        "open the Board and narrow the sidebar to 219 px",
        async () => {
          const show = sidebar.getByRole("button", {
            name: "Show Hylla",
            exact: true,
          });
          if (await show.isVisible()) await show.click();
          await sidebar
            .getByRole("toolbar", { name: "Hylla panels" })
            .getByRole("button", { name: "Board", exact: true })
            .click();
          // The right sidebar's real divider, not a synthetic narrow container.
          const handle = page.locator('[data-slot="resizable-handle"]').last();
          await handle.hover();
          const divider = await handle.boundingBox();
          const side = await sidebar.boundingBox();
          if (!divider || !side)
            throw new Error("the sidebar has no resize divider");
          await page.mouse.down();
          await page.mouse.move(
            divider.x + divider.width / 2 + side.width - 219,
            divider.y + divider.height / 2,
            { steps: 8 },
          );
          await page.mouse.up();
          await expect
            .poll(async () =>
              Math.abs(((await sidebar.boundingBox())?.width ?? 0) - 219),
            )
            .toBeLessThanOrEqual(2);
        },
      );
      const opener = sidebar.locator(`[data-board-card-id="${made.node_id}"]`);
      await step("wait for the card's opener on the Board", async () => {
        await boardTile(sidebar, made.node_id);
        await expect(opener).toBeVisible({ timeout: 30_000 });
      });
      await opener.click();
      // Below 768 px the open card leaves the sidebar for the window's full
      // width, and goes back when the window widens: one card, found where it
      // is, so the resize cases follow it.
      const detail = page.getByTestId("kanban-card-detail");
      const cardHome =
        viewport.width < 768
          ? page.locator("main [data-full-width-card]")
          : sidebar;
      await expect(cardHome.getByTestId("kanban-card-detail")).toBeVisible();
      const question = detail.locator(`[data-question-id="${asked.node_id}"]`);
      await expect(detail).toHaveAttribute("data-card-head", "hidden");
      await expect(
        detail.getByTestId("kanban-card-head-toggle"),
      ).toHaveAttribute("aria-expanded", "false");
      const details = detail.getByRole("button", {
        name: "Hide details",
        exact: true,
      });
      await expect(details).toHaveAttribute("aria-expanded", "true");
      await expect(detail.getByText(body, { exact: true })).toBeVisible();
      const questionHeading = question.getByRole("heading", {
        name: questionTitle,
        exact: true,
      });
      if (distinct) {
        await expect(questionHeading).toBeVisible();
        await expect(question).toHaveClass(/(^|\s)border(\s|$)/);
      } else {
        await expect(questionHeading).toHaveCount(0);
      }
      const trigger = question.getByRole("button", {
        name: new RegExp(`^Details of question by ${author}:`),
      });
      const label = await trigger.getAttribute("aria-label");
      if (!label) throw new Error("the question details trigger has no name");
      const popup = page.getByRole("dialog", { name: label, exact: true });
      const back = detail.getByTestId("kanban-card-back");
      const draft = "Unsent metadata review.";
      const box = detail.getByRole("textbox", {
        name: `Your reply to: ${questionTitle}`,
      });
      if (entropy) {
        await openPinnedBox(detail);
        await box.fill(draft);
        await trigger.scrollIntoViewIfNeeded();
      }
      await back.focus();
      await trigger.hover();
      await expect(popup).toBeVisible();
      const openNote = dynamicResize
        ? await popup.evaluateHandle((el, entropy) => {
            const state = { element: el, interrupted: false };
            const events: {
              type: string;
              target: string;
              relatedTarget: string;
              state: string | null;
              timestamp: number;
            }[] = [];
            let overflow = 0;
            const label = (target: EventTarget | null) => {
              if (!(target instanceof Element))
                return target === null ? "null" : "non-element";
              const node =
                target.closest("button, [data-testid], [role]") ?? target;
              return [
                node.tagName.toLowerCase(),
                node.getAttribute("data-testid"),
                node.getAttribute("role"),
                node.getAttribute("aria-label") ?? node.textContent?.trim(),
              ]
                .filter(Boolean)
                .join(" ")
                .replace(/\s+/g, " ")
                .slice(0, 120);
            };
            const record = (event: Event) => {
              if (events.length === 80) {
                events.shift();
                overflow += 1;
              }
              events.push({
                type: event.type,
                target: label(event.target),
                relatedTarget: label(
                  (event as FocusEvent | PointerEvent).relatedTarget,
                ),
                state: el.getAttribute("data-state"),
                timestamp: event.timeStamp,
              });
            };
            const types = ["focusin", "focusout", "pointerover", "pointerout"];
            if (entropy)
              for (const type of types)
                document.addEventListener(type, record, {
                  capture: true,
                  passive: true,
                });
            const observer = new MutationObserver((records) => {
              for (const record of records) {
                if (
                  record.type === "childList" &&
                  [...record.removedNodes].some(
                    (removed) => removed === el || removed.contains(el),
                  )
                )
                  state.interrupted = true;
                if (
                  record.target === el &&
                  record.type === "attributes" &&
                  record.attributeName === "data-state" &&
                  record.oldValue === "closed"
                ) {
                  state.interrupted = true;
                }
              }
              if (!el.isConnected || el.getAttribute("data-state") !== "open")
                state.interrupted = true;
            });
            observer.observe(document.body, {
              subtree: true,
              childList: true,
              attributes: true,
              attributeFilter: ["data-state"],
              attributeOldValue: true,
            });
            return {
              state,
              observer,
              events,
              get overflow() {
                return overflow;
              },
              label,
              cleanup: () => {
                observer.disconnect();
                if (entropy)
                  for (const type of types)
                    document.removeEventListener(type, record, true);
              },
            };
          }, entropy)
        : null;
      const measure = () =>
        popup.evaluate((el) => {
          const heading = document.querySelector(
            '[data-testid="kanban-card-detail"] [data-slot="card-title"]',
          );
          if (!heading) throw new Error("the card title is absent");
          const walker = document.createTreeWalker(
            heading,
            NodeFilter.SHOW_TEXT,
          );
          const textRects: DOMRect[] = [];
          let node: Node | null;
          while ((node = walker.nextNode()) !== null) {
            if (!node.textContent?.trim()) continue;
            const range = document.createRange();
            range.selectNodeContents(node);
            textRects.push(...range.getClientRects());
          }
          const toggle = heading.querySelector(
            '[data-testid="kanban-card-head-toggle"]',
          );
          if (!toggle) throw new Error("the card title toggle is absent");
          const toggleBox = toggle.getBoundingClientRect();
          const center = {
            x: toggleBox.left + toggleBox.width / 2,
            y: toggleBox.top + toggleBox.height / 2,
          };
          const hit = document.elementFromPoint(center.x, center.y);
          const box = el.getBoundingClientRect();
          const panel = heading.closest('[data-testid="kanban-card-detail"]');
          const header = panel?.querySelector('[data-slot="card-header"]');
          const body = panel?.querySelector('[data-testid="kanban-card-body"]');
          const trigger = Array.from(
            panel?.querySelectorAll('[data-slot="info-tip"]') ?? [],
          ).find(
            (button) =>
              button.getAttribute("aria-label") ===
              el.getAttribute("aria-label"),
          );
          if (!header || !body || !trigger)
            throw new Error("metadata placement landmarks are absent");
          const triggerBox = trigger.getBoundingClientRect();
          const viewportTop = window.visualViewport?.offsetTop ?? 0;
          const viewportBottom =
            viewportTop + (window.visualViewport?.height ?? window.innerHeight);
          const readingTop =
            Math.max(viewportTop, body.getBoundingClientRect().top) + 8;
          // Either side is valid, but a long note must use the larger available
          // reading area: 4px trigger gap and 8px window/header clearance.
          const usefulHeight = Math.min(
            el.scrollHeight,
            Math.max(
              triggerBox.top - 4 - readingTop,
              viewportBottom - 8 - Math.max(readingTop, triggerBox.bottom + 4),
            ),
          );
          const style = getComputedStyle(el);
          const popper = el.closest("[data-radix-popper-content-wrapper]");
          const clip = heading.getBoundingClientRect();
          const text = textRects
            .map((rect) => ({
              left: Math.max(rect.left, clip.left),
              right: Math.min(rect.right, clip.right),
              top: Math.max(rect.top, clip.top),
              bottom: Math.min(rect.bottom, clip.bottom),
            }))
            .filter((rect) => rect.right > rect.left && rect.bottom > rect.top);
          return {
            popup: box.toJSON(),
            trigger: triggerBox.toJSON(),
            header: header.getBoundingClientRect().toJSON(),
            body: body.getBoundingClientRect().toJSON(),
            bodyScroll: {
              top: body.scrollTop,
              clientHeight: body.clientHeight,
              scrollHeight: body.scrollHeight,
            },
            popupStyle: {
              side: el.getAttribute("data-side"),
              state: el.getAttribute("data-state"),
              maxHeight: style.maxHeight,
              availableWidth: style.getPropertyValue(
                "--radix-popper-available-width",
              ),
              availableHeight: style.getPropertyValue(
                "--radix-popper-available-height",
              ),
            },
            popper: popper
              ? {
                  rect: popper.getBoundingClientRect().toJSON(),
                  transform: getComputedStyle(popper).transform,
                }
              : null,
            usefulHeight,
            viewport: {
              top: viewportTop,
              bottom: viewportBottom,
              left: window.visualViewport?.offsetLeft ?? 0,
              right:
                (window.visualViewport?.offsetLeft ?? 0) +
                (window.visualViewport?.width ?? window.innerWidth),
            },
            titleHeading: clip.toJSON(),
            titleToggle: toggleBox.toJSON(),
            titleToggleCenter: center,
            titleToggleCenterHit: hit
              ? {
                  tag: hit.tagName.toLowerCase(),
                  testId: hit.getAttribute("data-testid"),
                  role: hit.getAttribute("role"),
                }
              : null,
            titleToggleCenterUncovered: hit !== null && toggle.contains(hit),
            headingIntersection: {
              x:
                Math.min(box.right, clip.right) - Math.max(box.left, clip.left),
              y:
                Math.min(box.bottom, clip.bottom) - Math.max(box.top, clip.top),
            },
            titleText: text,
            intersections: text
              .map((rect) => ({
                x:
                  Math.min(box.right, rect.right) -
                  Math.max(box.left, rect.left),
                y:
                  Math.min(box.bottom, rect.bottom) -
                  Math.max(box.top, rect.top),
              }))
              .filter((overlap) => overlap.x > 0.5 && overlap.y > 0.5),
          };
        });
      if (entropyDismissal) {
        await page.keyboard.press("Escape");
        await expect(popup).toBeHidden();
        await expect(trigger).toBeFocused();
        await page.mouse.move(4, 4);
        await trigger.hover();
        await expect(popup).toBeVisible();
        await page.mouse.move(4, 4);
        await expect(popup).toBeHidden();
        await expect(box).toHaveValue(draft);

        await trigger.hover();
        await expect(popup).toBeVisible();
        await trigger.click();
        await page.mouse.move(4, 4);
        // A clicked hover note must outlast the hover leave grace in real time.
        await page.waitForTimeout(200);
        await expect(popup).toBeVisible();
        const titleToggle = detail.getByTestId("kanban-card-head-toggle");
        expect(
          (await measure()).titleToggleCenterUncovered,
          "outside dismissal uses the uncovered title toggle",
        ).toBe(true);
        await expect(titleToggle).toHaveAttribute("aria-expanded", "false");
        await titleToggle.click();
        await expect(popup).toBeHidden();
        await expect(titleToggle).toHaveAttribute("aria-expanded", "true");
        await expect(detail).toBeVisible();
        await expect(box).toHaveValue(draft);
        await titleToggle.click();
        await expect(titleToggle).toHaveAttribute("aria-expanded", "false");
        await expect(box).toHaveValue(draft);

        await trigger.focus();
        await page.keyboard.press("Enter");
        await expect(popup).toBeVisible();
        const copyId = popup.getByRole("button", {
          name: "Copy ID",
          exact: true,
        });
        await copyId.focus();
        await expect(copyId).toBeFocused();
        await expect(copyId).toBeInViewport({ ratio: 1 });
        await page.keyboard.press("Enter");
        await expect
          .poll(() =>
            page.evaluate(
              () =>
                (window as unknown as { __metadataCopied?: string })
                  .__metadataCopied,
            ),
          )
          .toBe(asked.node_id);
        await expect(
          popup.getByRole("status").filter({ hasText: "Copied." }),
        ).toBeVisible();
        await page.keyboard.press("Escape");
        await expect(popup).toBeHidden();
        await expect(trigger).toBeFocused();
        await box.focus();
        await page.keyboard.press("End");
        await expect(titleToggle).toHaveAttribute("aria-expanded", "false");
        await titleToggle.click();
        await expect(titleToggle).toHaveAttribute("aria-expanded", "true");
        await expect(box).toBeFocused();
        await expect(box).toHaveValue(draft);
        await page.keyboard.type(" Still writing.");
        let typed = `${draft} Still writing.`;
        await expect(box).toHaveValue(typed);
        await expect(
          titleToggle,
          "typing in the short 533x320 window auto-folds the header",
        ).toHaveAttribute("aria-expanded", "false");
        await expect(box).toBeFocused();
        await page.keyboard.type(" Not sent.");
        typed += " Not sent.";
        await expect(box).toHaveValue(typed);
        await expect(box).toBeFocused();
        await expect(titleToggle).toHaveAttribute("aria-expanded", "false");
        await page.screenshot({
          path: testInfo.outputPath(
            "question-metadata-entropy-short-draft.png",
          ),
        });

        await page.setViewportSize({ width: 800, height: 600 });
        await expect(titleToggle).toHaveAttribute("aria-expanded", "false");
        await expect(box).toBeFocused();
        await expect(box).toHaveValue(typed);
        for (const [expanded, suffix] of [
          ["true", " More room."],
          ["false", " Still unsent."],
        ] as const) {
          await titleToggle.click();
          await expect(titleToggle).toHaveAttribute("aria-expanded", expanded);
          await expect(box).toBeFocused();
          await expect(box).toHaveValue(typed);
          await page.keyboard.type(suffix);
          typed += suffix;
          await expect(box).toHaveValue(typed);
          await expect(box).toBeFocused();
          await expect(titleToggle).toHaveAttribute("aria-expanded", expanded);
        }
        await page.screenshot({
          path: testInfo.outputPath("question-metadata-entropy-draft.png"),
        });
        // Only what a person can see: the board behind the open card keeps
        // the shared seed's failed-run badge hidden, and that is fair state.
        await expect(
          page
            .locator('[role="alert"], [data-tone="error"]')
            .filter({ visible: true }),
        ).toHaveCount(0);
        return;
      }
      if (dynamicResize && openNote) {
        const samples: unknown[] = [];
        let phase = "interrupted-hover";
        let lastGeometry: Awaited<ReturnType<typeof measure>> | null = null;
        let geometryPollCount = 0;
        const attachFailure = async (checkpoint: string) => {
          const note = await openNote.evaluate((handle) => {
            const original = handle.state.element;
            const current = [
              ...document.querySelectorAll('[role="dialog"]'),
            ].find(
              (el) =>
                el.getAttribute("aria-label") ===
                original.getAttribute("aria-label"),
            );
            return {
              identity: current === original,
              connected: original.isConnected,
              state: original.getAttribute("data-state") === "open",
              interrupted: handle.state.interrupted,
              currentState: current?.getAttribute("data-state") ?? null,
              originalState: original.getAttribute("data-state"),
              activeElement: handle.label(document.activeElement),
              events: handle.events,
              overflow: handle.overflow,
            };
          });
          await testInfo.attach(`question-metadata-${phase}-${checkpoint}`, {
            body: JSON.stringify(
              { phase, checkpoint, geometryPollCount, lastGeometry, note },
              null,
              2,
            ),
            contentType: "application/json",
          });
          await testInfo.attach(
            `question-metadata-${phase}-${checkpoint}-screenshot`,
            {
              body: await page.screenshot(),
              contentType: "image/png",
            },
          );
        };
        const sameOpenNote = async (expectBackFocus = true) => {
          try {
            expect(
              await popup.evaluate(
                (el, handle) =>
                  el === handle.state.element &&
                  el.isConnected &&
                  el.getAttribute("data-state") === "open" &&
                  !handle.state.interrupted,
                openNote,
              ),
              "the original hover note stays mounted and open; never close/reopen",
            ).toBe(true);
            if (expectBackFocus) await expect(back).toBeFocused();
          } catch (error) {
            try {
              await attachFailure("same-open-note");
            } catch (attachmentError) {
              throw new AggregateError(
                [error, attachmentError],
                "Note continuity failed; failure evidence could not be attached",
              );
            }
            throw error;
          }
        };
        const pointInsideNote = async () => {
          const box = await popup.boundingBox();
          if (!box)
            throw new Error("the open metadata note lost its box on resize");
          await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
        };
        try {
          if (entropy) {
            const destination = await popup.boundingBox();
            if (!destination)
              throw new Error("the open metadata note has no return target");
            // Browser time, not protocol latency, defines the interrupted leave.
            await page.clock.pauseAt(
              await page.evaluate(() => Date.now() + 1_000),
            );
            try {
              await page.mouse.move(4, 4);
              await page.clock.runFor(50);
              await page.mouse.move(
                destination.x + destination.width / 2,
                destination.y + destination.height / 2,
              );
              await page.clock.runFor(200);
              await sameOpenNote();
            } finally {
              await page.clock.resume();
            }
            await expect(box).toHaveValue(draft);
          }
          for (const [nextPhase, size] of [
            ["short-open", { width: 533, height: 320 }],
            ["expanded-open", { width: 800, height: 600 }],
            ["short-again-open", { width: 533, height: 320 }],
          ] as const) {
            phase = nextPhase;
            lastGeometry = null;
            geometryPollCount = 0;
            if (entropy && phase !== "short-open") {
              // Protocol round trips must not consume the person's hover transit budget.
              await page.clock.pauseAt(
                await page.evaluate(() => Date.now() + 1_000),
              );
              try {
                await page.setViewportSize(size);
                await page.clock.runFor(50);
                await pointInsideNote();
                await page.clock.runFor(200);
              } finally {
                await page.clock.resume();
              }
            } else {
              if (phase !== "short-open") await page.setViewportSize(size);
              await pointInsideNote();
            }
            try {
              await expect
                .poll(
                  async () => {
                    geometryPollCount += 1;
                    const at = await measure();
                    lastGeometry = at;
                    const problems: string[] = [];
                    if (
                      Math.abs(
                        at.viewport.right - at.viewport.left - size.width,
                      ) > 0.5 ||
                      Math.abs(
                        at.viewport.bottom - at.viewport.top - size.height,
                      ) > 0.5
                    )
                      problems.push("viewport not resized");
                    if (
                      at.popup.left < at.viewport.left - 0.5 ||
                      at.popup.right > at.viewport.right + 0.5 ||
                      at.popup.top <
                        Math.max(at.viewport.top, at.body.top) + 8 - 0.5 ||
                      at.popup.bottom > at.viewport.bottom - 8 + 0.5
                    )
                      problems.push("popup outside reading viewport");
                    if (
                      !at.titleText.length ||
                      at.intersections.length ||
                      (at.headingIntersection.x > 0.5 &&
                        at.headingIntersection.y > 0.5) ||
                      !at.titleToggleCenterUncovered
                    )
                      problems.push("title covered");
                    if (at.popup.height < at.usefulHeight - 1)
                      problems.push("available reading height unused");
                    return problems;
                  },
                  {
                    message: `${phase}: current title clearance, containment and actual above/below reading room`,
                  },
                )
                .toEqual([]);
            } catch (error) {
              try {
                await attachFailure("geometry");
              } catch (attachmentError) {
                throw new AggregateError(
                  [error, attachmentError],
                  "Note geometry failed; failure evidence could not be attached",
                );
              }
              throw error;
            }
            await pointInsideNote();
            await sameOpenNote();
            const thread = detail.getByTestId("kanban-card-body");
            const threadTop = await thread.evaluate((el) => el.scrollTop);
            const scrollState = () =>
              popup.evaluate((el) => ({
                top: el.scrollTop,
                max: el.scrollHeight - el.clientHeight,
                horizontalOverflow: el.scrollWidth - el.clientWidth,
              }));
            const before = await scrollState();
            expect(
              before.horizontalOverflow,
              `${phase}: no hidden horizontal content`,
            ).toBeLessThanOrEqual(1);
            if (size.height === 320)
              expect(
                before.max,
                `${phase}: short note really overflows`,
              ).toBeGreaterThan(1);
            if (before.max > 1) await page.mouse.wheel(0, before.max + 100);
            await expect
              .poll(
                async () => {
                  const at = await scrollState();
                  return at.max - at.top;
                },
                {
                  message: `${phase}: wheel reaches Copy without focus or scripted scrolling`,
                },
              )
              .toBeLessThanOrEqual(1);
            const copy = popup.getByRole("button", { name: /^Copy / }).last();
            await expect(copy).toBeInViewport({ ratio: 1 });
            expect(
              await copy.evaluate((button) => {
                const rect = button.getBoundingClientRect();
                const hit = document.elementFromPoint(
                  rect.left + rect.width / 2,
                  rect.top + rect.height / 2,
                );
                const surface = button.closest('[role="dialog"]');
                if (!surface) throw new Error("Copy lost its note");
                const bounds = surface.getBoundingClientRect();
                return (
                  hit !== null &&
                  button.contains(hit) &&
                  rect.top >= bounds.top + surface.clientTop - 0.5 &&
                  rect.bottom <=
                    bounds.top + surface.clientTop + surface.clientHeight + 0.5
                );
              }),
              `${phase}: Copy is inside the note and uncovered`,
            ).toBe(true);
            expect(
              await thread.evaluate((el) => el.scrollTop),
              `${phase}: wheel leaves thread in place`,
            ).toBe(threadTop);
            await sameOpenNote();
            if (entropy && phase === "short-again-open") {
              const expectedCopy = await copy.evaluate(
                (button) =>
                  button.closest("dd")?.querySelector("span")?.textContent,
              );
              expect(
                expectedCopy,
                "the last Copy has a real metadata value",
              ).toBeTruthy();
              await page.evaluate(() =>
                Object.assign(window, { __metadataCopyRefused: true }),
              );
              try {
                await copy.click();
                const error = popup.getByRole("alert");
                await expect(error).toHaveText(
                  "Couldn't copy. Select the text and copy it. Reason: Isolated clipboard refused the copy",
                );
                await expect(error).toHaveAttribute("data-tone", "error");
                await error.scrollIntoViewIfNeeded();
                await expect(error).toBeInViewport({ ratio: 1 });
                await expect(box).toHaveValue(draft);
                expect(
                  await page.evaluate(
                    () =>
                      (window as unknown as { __metadataCopied?: string })
                        .__metadataCopied,
                  ),
                ).toBeUndefined();
              } finally {
                await page.evaluate(() =>
                  Object.assign(window, { __metadataCopyRefused: false }),
                );
              }
              await copy.click();
              await expect
                .poll(() =>
                  page.evaluate(
                    () =>
                      (window as unknown as { __metadataCopied?: string })
                        .__metadataCopied,
                  ),
                )
                .toBe(expectedCopy);
              await expect(
                popup.getByRole("status").filter({ hasText: "Copied." }),
              ).toBeVisible();
              await expect(popup.getByRole("alert")).toHaveCount(0);
              await expect(box).toHaveValue(draft);
              await sameOpenNote(false);
            }
            samples.push({
              phase,
              size,
              geometry: await measure(),
              scroll: await scrollState(),
            });
            await page.screenshot({
              path: testInfo.outputPath(`question-metadata-${phase}.png`),
            });
            await sameOpenNote(!entropy || phase !== "short-again-open");
            if (before.max > 1) await page.mouse.wheel(0, -(before.max + 100));
            await expect
              .poll(async () => (await scrollState()).top, {
                message: `${phase}: wheel returns to the note's start`,
              })
              .toBeLessThanOrEqual(1);
          }
          await testInfo.attach("question-metadata-open-resize", {
            body: JSON.stringify(
              {
                samples,
                ...(entropyPlacement
                  ? {
                      hoverTransit: {
                        clock: "paused only during transit",
                        leaveMs: 50,
                        settledMs: 200,
                      },
                    }
                  : {}),
                oracle:
                  "same DOM note with mutation history; actual viewport reflow, no native zoom; sampled geometry and Copy hit testing",
              },
              null,
              2,
            ),
            contentType: "application/json",
          });
          await sameOpenNote(!entropy);
        } finally {
          await openNote.evaluate(({ cleanup }) => cleanup());
          await openNote.dispose();
        }
        if (entropy) {
          // Outside focus must leave a real focused control inside the note.
          const copyId = popup.getByRole("button", {
            name: "Copy ID",
            exact: true,
          });
          await copyId.focus();
          await expect(copyId).toBeFocused();
          await back.focus();
          await expect(popup).toBeHidden();
          await expect(back).toBeFocused();
          await expect(box).toHaveValue(draft);
          await trigger.focus();
          await page.keyboard.press("Enter");
          await expect(popup).toBeVisible();
          await expect(box).toHaveValue(draft);
        }
        await page.keyboard.press("Escape");
        await expect(popup).toBeHidden();
        await expect(trigger).toBeFocused();
        // Only what a person can see; the hidden board may hold a failed run.
        await expect(
          page
            .locator('[role="alert"], [data-tone="error"]')
            .filter({ visible: true }),
        ).toHaveCount(0);
        return;
      }
      const opening = await measure();
      await expect(back).toBeFocused();
      await expect(
        popup.locator(`[data-entry-details="${asked.node_id}"]`),
      ).toBeVisible();
      expect(
        await popup.evaluate(
          (el) => el.closest('[data-testid="kanban-card-detail"]') === null,
        ),
        "the named metadata surface is portalled outside the card",
      ).toBe(true);
      await popup.evaluate(async (el) => {
        await Promise.all(
          el.getAnimations().map((animation) => animation.finished),
        );
      });
      const settled = await measure();
      const geometry = {
        fixture,
        layoutZoom: zoom,
        physicalWindow: { width: 800, height },
        zoomOracle:
          "CSS viewport reflow only; native webview zoom not exercised",
        viewport: page.viewportSize(),
        // The sidebar, or the full-width slot that holds the card below 768 px.
        cardHome: await cardHome.boundingBox(),
        head: await detail.getAttribute("data-card-head"),
        detailsExpanded: await details.getAttribute("aria-expanded"),
        questionHeading: await questionHeading.count(),
        opening,
        settled,
      };
      const geometryPath = testInfo.outputPath(
        "question-metadata-title-geometry.json",
      );
      await writeFile(geometryPath, JSON.stringify(geometry, null, 2));
      await testInfo.attach("question-metadata-title-geometry", {
        path: geometryPath,
        contentType: "application/json",
      });
      await page.screenshot({
        path: testInfo.outputPath("question-metadata-header.png"),
      });
      for (const [phase, at] of Object.entries({ opening, settled })) {
        expect
          .soft(
            at.popup.left,
            `${phase}: metadata popup left edge stays inside the visual viewport`,
          )
          .toBeGreaterThanOrEqual(at.viewport.left - 0.5);
        expect
          .soft(
            at.popup.right,
            `${phase}: metadata popup right edge stays inside the visual viewport`,
          )
          .toBeLessThanOrEqual(at.viewport.right + 0.5);
        expect
          .soft(at.titleText.length, `${phase}: real title text is drawn`)
          .toBeGreaterThan(0);
        expect
          .soft(
            at.headingIntersection.x > 0.5 && at.headingIntersection.y > 0.5,
            `${phase}: question metadata must not overlap the card h2`,
          )
          .toBe(false);
        expect
          .soft(
            at.intersections,
            `${phase}: question metadata must not overlap card title text by more than 0.5px on both axes`,
          )
          .toEqual([]);
        expect
          .soft(
            at.titleToggleCenterUncovered,
            `${phase}: the title-toggle center must still hit its real button; hit=${at.titleToggleCenterHit}`,
          )
          .toBe(true);
      }

      expect
        .soft(
          settled.popup.height,
          `metadata uses the available reading height; geometry=${JSON.stringify(settled)}`,
        )
        .toBeGreaterThanOrEqual(settled.usefulHeight - 1);
      expect
        .soft(
          settled.popup.bottom,
          "metadata stays above the visual viewport bottom",
        )
        .toBeLessThanOrEqual(settled.viewport.bottom - 8 + 0.5);

      const note = await popup.boundingBox();
      if (!note) throw new Error("the metadata popup has no box");
      await page.mouse.move(note.x + note.width / 2, note.y + note.height / 2, {
        steps: 8,
      });
      await page.waitForTimeout(200);
      await expect(popup).toBeVisible();
      await expect(back).toBeFocused();
      const contents = popup.locator(`[data-entry-details="${asked.node_id}"]`);
      await expect(contents.locator("dt").first()).toBeVisible();
      await expect(contents).toContainText(asked.node_id);
      const scrollState = () =>
        popup.evaluate((el) => ({
          top: el.scrollTop,
          max: el.scrollHeight - el.clientHeight,
          horizontalOverflow: el.scrollWidth - el.clientWidth,
          overflowY: getComputedStyle(el).overflowY,
        }));
      const initialScroll = await scrollState();
      const lastCopy = popup.getByRole("button", { name: /^Copy / }).last();
      const lastCopyBelow = () =>
        lastCopy.evaluate((button) => {
          const surface = button.closest('[role="dialog"]');
          if (!surface) throw new Error("Copy has no metadata dialog");
          const bounds = surface.getBoundingClientRect();
          const bottom = Math.min(
            window.innerHeight,
            bounds.top + surface.clientTop + surface.clientHeight,
          );
          return button.getBoundingClientRect().top - bottom;
        });
      const initialLastCopyBelow = await lastCopyBelow();
      if (overflow) {
        expect(
          initialScroll.max,
          "the short layout must exercise real metadata overflow",
        ).toBeGreaterThan(1);
        expect(
          initialScroll.top,
          "metadata starts at its first content",
        ).toBeLessThanOrEqual(1);
        expect(
          initialLastCopyBelow,
          "the last Copy starts below the popup's visible area",
        ).toBeGreaterThan(1);
      }
      expect
        .soft(
          initialScroll.horizontalOverflow,
          "metadata has no hidden horizontal content",
        )
        .toBeLessThanOrEqual(1);
      const popupWheel = async (dy: number) => {
        const box = await popup.boundingBox();
        if (!box) throw new Error("the metadata popup has no wheel target");
        const viewport = page.viewportSize();
        if (!viewport) throw new Error("the metadata popup has no viewport");
        // Stay in the visible part even when the containment assertion fails.
        await page.mouse.move(
          (Math.max(0, box.x) + Math.min(viewport.width, box.x + box.width)) /
            2,
          (Math.max(0, box.y) + Math.min(viewport.height, box.y + box.height)) /
            2,
        );
        await page.mouse.wheel(0, dy);
      };
      const threadTop = await detail
        .getByTestId("kanban-card-body")
        .evaluate((el) => el.scrollTop);
      if (initialScroll.max > 1) {
        expect(
          initialScroll.overflowY,
          "overflowing metadata owns its vertical scroll",
        ).toMatch(/^(auto|scroll)$/);
        await popupWheel(initialScroll.max + 100);
        await expect
          .poll(
            async () => {
              const at = await scrollState();
              return at.max - at.top;
            },
            { message: "a real wheel reaches the metadata's last content" },
          )
          .toBeLessThanOrEqual(1);
        expect(
          await detail
            .getByTestId("kanban-card-body")
            .evaluate((el) => el.scrollTop),
          "a forward metadata wheel does not move the question thread",
        ).toBe(threadTop);
        await expect(lastCopy).toBeInViewport({ ratio: 1 });
        const reverseThreadTop = await detail
          .getByTestId("kanban-card-body")
          .evaluate((el) => el.scrollTop);
        await popupWheel(-(initialScroll.max + 100));
        await expect
          .poll(async () => (await scrollState()).top, {
            message: "a reverse wheel reaches the metadata's first content",
          })
          .toBeLessThanOrEqual(1);
        expect(
          await detail
            .getByTestId("kanban-card-body")
            .evaluate((el) => el.scrollTop),
          "a reverse metadata wheel does not move the question thread",
        ).toBe(reverseThreadTop);
        if (overflow)
          expect(
            await lastCopyBelow(),
            "reverse wheel returns to the clipped last Copy state",
          ).toBeGreaterThan(1);
      }
      // Text rectangles prove popup/viewport containment only, not visibility
      // through nested clipping ancestors or overlapping content.
      const contained = new Set<number>();
      const scrollSamples: { top: number; max: number }[] = [];
      const scanContent = async () => {
        const at = await popup.evaluate((el) => {
          const box = el.getBoundingClientRect();
          const left = Math.max(0, box.left + el.clientLeft);
          const right = Math.min(
            window.innerWidth,
            box.left + el.clientLeft + el.clientWidth,
          );
          const top = Math.max(0, box.top + el.clientTop);
          const bottom = Math.min(
            window.innerHeight,
            box.top + el.clientTop + el.clientHeight,
          );
          const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
          const parts: { label: string; shown: boolean }[] = [];
          for (let node = walker.nextNode(); node; node = walker.nextNode()) {
            if (
              !node.textContent?.trim() ||
              node.parentElement?.closest('[aria-hidden="true"]')
            )
              continue;
            const range = document.createRange();
            range.selectNodeContents(node);
            for (const rect of range.getClientRects()) {
              if (rect.width <= 0 || rect.height <= 0) continue;
              parts.push({
                label: node.textContent,
                shown:
                  rect.left >= left - 0.5 &&
                  rect.right <= right + 0.5 &&
                  rect.top >= top - 0.5 &&
                  rect.bottom <= bottom + 0.5,
              });
            }
          }
          for (const button of el.querySelectorAll("button")) {
            const rect = button.getBoundingClientRect();
            const hit = document.elementFromPoint(
              rect.left + rect.width / 2,
              rect.top + rect.height / 2,
            );
            parts.push({
              label:
                button.getAttribute("aria-label") ??
                button.textContent ??
                "button",
              shown:
                rect.left >= left - 0.5 &&
                rect.right <= right + 0.5 &&
                rect.top >= top - 0.5 &&
                rect.bottom <= bottom + 0.5 &&
                hit !== null &&
                button.contains(hit),
            });
          }
          return {
            parts,
            step: Math.max(1, el.clientHeight / 2),
            top: el.scrollTop,
            max: el.scrollHeight - el.clientHeight,
          };
        });
        at.parts.forEach((part, index) => {
          if (part.shown) contained.add(index);
        });
        scrollSamples.push({ top: at.top, max: at.max });
        return at;
      };
      let scanned = await scanContent();
      const scanBudget = Math.ceil(scanned.max / scanned.step) + 2;
      for (
        let turn = 0;
        scanned.max - scanned.top > 1 && turn < scanBudget;
        turn += 1
      ) {
        const target = Math.min(scanned.max, scanned.top + scanned.step);
        await popupWheel(target - scanned.top);
        await expect
          .poll(
            async () => {
              const at = await scrollState();
              return at.top >= target - 1 || at.max - at.top <= 1;
            },
            {
              message: `metadata wheel reaches observed-position target ${target} or its endpoint`,
            },
          )
          .toBe(true);
        expect(
          await detail
            .getByTestId("kanban-card-body")
            .evaluate((el) => el.scrollTop),
          "each intermediate metadata wheel leaves the question thread in place",
        ).toBe(threadTop);
        scanned = await scanContent();
      }
      expect(
        scanned.max - scanned.top,
        "the bounded scan reaches the observed metadata endpoint",
      ).toBeLessThanOrEqual(1);
      expect
        .soft(
          scanned.parts
            .filter((_, index) => !contained.has(index))
            .map((part) => part.label),
          "each sampled metadata rectangle fits the popup and viewport at some observed scroll position; not a text visibility proof",
        )
        .toEqual([]);
      await testInfo.attach("question-metadata-scroll", {
        body: JSON.stringify(
          {
            initialScroll,
            initialLastCopyBelow,
            requiredOverflow: overflow,
            finalScroll: await scrollState(),
            oracle:
              "observed wheel targets and popup/viewport rectangle containment only; continuous settling, nested clipping and text occlusion unmeasured",
            scrollSamples,
            contained: contained.size,
            parts: scanned.parts,
          },
          null,
          2,
        ),
        contentType: "application/json",
      });
      await expect(back).toBeFocused();
      await page.keyboard.press("Escape");
      await expect(popup).toBeHidden();
      await expect(trigger).toBeFocused();
      await page.mouse.move(viewport.width / 2, viewport.height - 10);
      await trigger.focus();
      await page.keyboard.press("Enter");
      await expect(popup).toBeVisible();
      const copy = popup.getByRole("button", { name: "Copy ID", exact: true });
      await copy.focus();
      await expect(copy).toBeInViewport({ ratio: 1 });
      await page.keyboard.press("Enter");
      await expect
        .poll(() =>
          page.evaluate(
            () =>
              (window as unknown as { __metadataCopied?: string })
                .__metadataCopied,
          ),
        )
        .toBe(asked.node_id);
      await expect(
        popup.getByRole("status").filter({ hasText: "Copied." }),
      ).toBeVisible();
      await page.keyboard.press("Escape");
      await expect(popup).toBeHidden();
      await expect(trigger).toBeFocused();
      await expect(detail).toBeVisible();
      // Only what a person can see; the hidden board may hold a failed run.
      await expect(
        page
          .locator('[role="alert"], [data-tone="error"]')
          .filter({ visible: true }),
      ).toHaveCount(0);
    });
  }
  for (const phone of PHONES) {
    test(`phone ${phone.name}: the header gives way to the thread while a reply is typed`, async ({
      page,
    }, testInfo) => {
      test.skip(
        !testInfo.project.name.endsWith("375x667"),
        "sets its own phone size; one project per engine runs it",
      );
      const errors = collectBrowserErrors(page);
      const card = await longCard(page, testInfo, `phone${phone.width}`);
      await page.setViewportSize({ width: phone.width, height: phone.height });
      const { detail, question, box } = await open(page, card, true);
      const shot = (step: string) =>
        page.screenshot({
          path: testInfo.outputPath(
            `answer-${phone.name}-${step}-${testInfo.project.name}.png`,
          ),
        });
      const title = detail.locator('[data-slot="card-title"]');

      // Opened: the one bar, one line (DL-607), the box opened by the person.
      await shot("1-opened");
      expect((await layout(page)).headerPx).toBeLessThanOrEqual(52);

      // The keyboard comes up under the focused box.
      await showKeyboard(page, phone.keyboard);
      await page.keyboard.type("B, with a note.");
      await expect(detail.getByTestId("composer-to-line")).toBeVisible();
      // The seeded asker is no session an agent holds, so the reply starts
      // from the board's default, `orchestrator`, by its current name.
      await expect(detail.getByTestId("composer-to-line")).toHaveAccessibleName(
        "To orch. Change who gets this",
      );
      await shot("2-typing");
      expect((await layout(page)).head).toBe("hidden");
      await expect
        .poll(async () => questionReadable(await layout(page)))
        .toBe("readable");
      const typing = await layout(page);
      // One line: back, then the title cut short.
      expect(typing.headerPx, "the header takes one line").toBeLessThanOrEqual(
        52,
      );
      expect(typing.formUnderThread, "the box is pinned under the thread").toBe(
        true,
      );
      expect(typing.backShown).toBe(true);
      // One header, never the header and a copy of it (DL-495 item 6).
      await expect(detail.getByText(card.title, { exact: true })).toHaveCount(
        1,
      );
      await expect(title).toBeVisible();
      await expect(detail).toHaveAccessibleName(card.title);
      const composerHeading = detail.locator("[data-composer-head] label");
      await expect(composerHeading).toBeVisible();
      expect(
        await composerHeading.evaluate(
          (el) => el.scrollWidth <= el.clientWidth,
        ),
        "the reply heading is whole beside its compact To label",
      ).toBe(true);
      await expect(
        detail.locator('[data-testid="composer-to-line"]:visible'),
      ).toBeInViewport({ ratio: 1 });

      // A long question is read by scrolling the thread; nothing is laid
      // over it, the header stays away, and the box stays pinned under it,
      // in view, with what is typed.
      await question
        .getByRole("button", { name: /^Show full question/ })
        .click();
      await box.focus();
      await expect
        .poll(async () => (await layout(page)).scrollable)
        .toBeGreaterThan(1000);
      await wheel(page, 800);
      await expect
        .poll(async () => (await layout(page)).scrollTop)
        .toBeGreaterThan(600);
      await wheel(page, -400);
      await expect
        .poll(async () => {
          const at = await layout(page);
          return at.scrollable - at.scrollTop;
        })
        .toBeGreaterThan(400);
      const mid = await layout(page);
      expect(mid.head).toBe("hidden");
      expect(mid.formUnderThread).toBe(true);
      expect(
        mid.scrollable - mid.scrollTop,
        "not at the end of the card",
      ).toBeGreaterThan(100);
      await expect(box).toBeInViewport({ ratio: 1 });
      await expect(box).toBeFocused();
      // Last in each step: a screenshot resizes the window, which the phone
      // handling answers as a turn by bringing the box back into view.
      await shot("3-long-scrolled");

      // Typed into, the box grows a line at a time and stays above the
      // keyboard while it does.
      const boxHeight = async () => (await box.boundingBox())?.height ?? 0;
      const oneLine = await boxHeight();
      for (const line of ["\nSecond line.", "\nThird line."]) {
        await page.keyboard.type(line);
      }
      await expect.poll(boxHeight).toBeGreaterThan(oneLine + 30);
      const grownBox = await box.boundingBox();
      const boxBottom = (grownBox?.y ?? 0) + (grownBox?.height ?? 0);
      const grown = await layout(page);
      expect(boxBottom).toBeLessThanOrEqual(grown.keyboardTop + 0.5);
      await shot("3b-box-grown");
      const axeGrown = await new AxeBuilder({ page })
        .include('[data-testid="kanban-card-detail"]')
        .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
        .analyze();
      expect(
        axeGrown.violations,
        JSON.stringify(axeGrown.violations, null, 2),
      ).toEqual([]);

      // Scrolling back up to re-read leaves the header as it is: the room is
      // the thread's while a reply is typed above the keyboard.
      const atBox = (await layout(page)).scrollTop;
      await wheel(page, -60);
      await expect
        .poll(async () => (await layout(page)).scrollTop)
        .toBeLessThan(atBox - 30);
      await wheel(page, -(atBox + 400));
      await expect.poll(async () => (await layout(page)).scrollTop).toBe(0);
      // And a pull down at the top.
      await wheel(page, -120);
      expect((await layout(page)).head).toBe("hidden");
      expect(
        questionReadable(await layout(page)),
        "the question's first lines, not a header, fill the room",
      ).toBe("readable");
      await shot("4-scrolled-up");

      // A press on the title opens the header, with the card's actions by
      // name (DL-605 item 2), and keeps it open; the keyboard stays up.
      const press = detail.getByTestId("kanban-card-head-toggle");
      await expect(press).toBeVisible();
      await expect(press).toHaveAttribute("aria-expanded", "false");
      expect(
        (await press.boundingBox())?.height ?? 0,
        "a 44pt target",
      ).toBeGreaterThanOrEqual(44);
      await press.click();
      await expect.poll(async () => (await layout(page)).head).toBe("shown");
      await expect(box).toBeFocused();
      await shot("4b-header-open");
      expect((await layout(page)).backShown).toBe(true);
      await expect(title).toBeVisible();
      const cardRouting = detail.getByRole("button", {
        name: "Change who gets this card",
        includeHidden: true,
      });
      if ((await detail.getAttribute("data-card-tight")) !== null) {
        await expect(cardRouting).toBeHidden();
        await cardRouting.evaluate((button: HTMLButtonElement) =>
          button.focus(),
        );
        await expect(box).toBeFocused();
      } else {
        await expect(cardRouting).toBeVisible();
      }

      // The card's actions on a phone: one ⋯, a finger's size, at the right
      // of the bar (DL-610 item 1).
      const move = detail.getByRole("button", { name: "Card actions" });
      await expect(move).toBeVisible();
      await expect(move).toBeInViewport({ ratio: 1 });
      const moveBox = await move.boundingBox();
      expect(moveBox?.width ?? 0).toBeGreaterThanOrEqual(44);
      expect(moveBox?.height ?? 0).toBeGreaterThanOrEqual(44);
      await shot("4c-card-actions-typing");

      // Kept open: the next key typed leaves it, and is typed.
      await page.keyboard.type(" More.");
      await expect(box).toHaveValue(
        "B, with a note.\nSecond line.\nThird line. More.",
      );
      await page.waitForTimeout(200);
      expect((await layout(page)).head).toBe("shown");

      // A press on the title folds it again at once, and the keyboard stays.
      await press.click();
      await expect.poll(async () => (await layout(page)).head).toBe("hidden");
      await expect(box).toBeFocused();
      await page.keyboard.type(" And more.");
      // Folded, the bar is one line again, and Actions stays on it.
      await expect(move).toBeVisible();
      await expect(detail.getByText(/^In /)).toBeHidden();

      // The keyboard put away: the header stays as the person left it.
      await box.blur();
      await showKeyboard(page, 0);
      await page.waitForTimeout(200);
      expect((await layout(page)).head).toBe("hidden");
      await shot("5-keyboard-away");

      await expect(box).toHaveValue(
        "B, with a note.\nSecond line.\nThird line. More. And more.",
      );
      await expect(page.locator('[role="alert"]')).toHaveCount(0);
      expectBrowserErrors(errors, testInfo);
    });
  }

  for (const zoom of [1, 1.5]) {
    for (const twoLines of [false, true]) {
      test(`reply routing at ${zoom * 100}% keeps whole names in their own row while typing${twoLines ? " with two lines" : ""}`, async ({
        page,
      }, testInfo) => {
        test.skip(
          !testInfo.project.name.endsWith("375x667"),
          "one phone project per engine runs each zoom",
        );
        const errors = collectBrowserErrors(page);
        let card: FreeCard;
        // The pickers offer only the names an agent holds now, and a name is
        // held by one session at a time, so each case holds its own. Four
        // letters stand where `team` stood, so the names keep their length
        // and take two lines as before.
        const tag = caseLetters(testInfo, 4);
        const names = [
          `e2e-accessibility-review-${tag}`,
          `e2e-frontend-build-${tag}`,
        ];
        if (twoLines) {
          await hold(names);
          // The canonical run repeats each case in parallel; testId differs
          // per repeat where the clock may not.
          const key = `e2e-wrap-${testInfo.project.name}-${zoom}-${testInfo.testId}-${Date.now().toString(36)}`;
          const made = workWrite("hylla_card_create", {
            card_id: key,
            author: "e2e-orchestrator",
            column: "backlog",
            title: "Whole routing names",
            body: "Choose how to show long board questions.",
          }) as { node_id: string };
          for (const agentId of names) {
            workWrites(
              [
                [
                  "hylla_card_comment",
                  {
                    card_id: key,
                    agent_id: agentId,
                    body: "Ready to receive a reply.",
                  },
                ],
              ],
              { cardKey: key, agentId },
            );
          }
          const seeded = seedBoard.cards.find(
            (c) => c.key === "e2e-long-mobile-375x667",
          );
          if (seeded === undefined)
            throw new Error("the seed declares no e2e-long-mobile-375x667");
          workWrite("hylla_question_ask", {
            card_id: key,
            author: "e2e-orchestrator",
            title: HEADLINE,
            body: seeded.questions[0].body,
          });
          card = {
            id: made.node_id,
            title: "Whole routing names",
            column: "backlog",
            questions: [{ answers: [] }],
          };
        } else {
          card = await longCard(page, testInfo, `routing${zoom * 100}`);
        }
        await page.setViewportSize({
          width: Math.round(402 / zoom),
          height: Math.round(874 / zoom),
        });
        const { detail, box } = await open(page, card, true, twoLines);
        await showKeyboard(page, Math.round(405 / zoom));
        if (twoLines) {
          // Read the question in the keyboard-shortened thread before typing.
          await detail
            .locator("[data-question-id] h3")
            .scrollIntoViewIfNeeded();
        }
        expect(
          questionReadable(await layout(page)),
          "question visible before the first typed key",
        ).toBe("readable");
        const beforeTyping = await layout(page);
        await testInfo.attach("thread-before-typing", {
          body: JSON.stringify(beforeTyping, null, 2),
          contentType: "application/json",
        });
        await page.keyboard.type("A reply with whole recipient names.");
        const form = detail.getByTestId("kanban-answer-form");
        const routing = form.getByTestId("composer-to-line");
        await expect(routing).toBeVisible();
        if (twoLines) {
          await routing.click();
          const choices = page.getByRole("menuitemcheckbox");
          for (const choice of await choices.all()) {
            const name = (await choice.textContent())?.trim() ?? "";
            if (
              ((await choice.getAttribute("aria-checked")) === "true") !==
              names.includes(name)
            )
              await choice.click();
          }
          await page.keyboard.press("Escape");
          await page.locator('[role="menu"]').waitFor({ state: "detached" });
          await box.focus();
          await expect(routing).toHaveAttribute(
            "data-recipients",
            JSON.stringify(names),
          );
          const lines = await routing
            .locator("[data-composer-to-words]")
            .evaluate((el) => {
              const range = document.createRange();
              range.selectNodeContents(el);
              return new Set(
                [...range.getClientRects()]
                  .filter((r) => r.width > 0)
                  .map((r) => Math.round(r.top)),
              ).size;
            });
          expect(
            lines,
            "the real recipient names actually take two lines",
          ).toBe(2);
        }
        await page.screenshot({
          path: testInfo.outputPath(
            `reply-routing-${zoom * 100}-${twoLines ? "two-lines" : "defaults"}-${testInfo.project.name}.png`,
          ),
        });
        const readable = await form.evaluate((el) => {
          const button = el.querySelector('[data-testid="composer-to-line"]');
          const heading = el.querySelector("[data-composer-head] label");
          if (!button || !heading)
            throw new Error("no routing or reply heading");
          const icons = [...button.querySelectorAll("svg")].map((icon) =>
            icon.getBoundingClientRect(),
          );
          const problems: string[] = [];
          const recipients = JSON.parse(
            button.getAttribute("data-recipients") ?? "null",
          ) as string[];
          const text = (button as HTMLElement).innerText.trim();
          // Landscape has a separate compact-row rule; these cases are portrait.
          const portraitTyping =
            document.documentElement.dataset.keyboard === "open" &&
            matchMedia("(orientation: portrait)").matches;
          const words = (names: string[]) =>
            names.length < 2
              ? names.join("")
              : `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
          if (text !== `To ${words(recipients)}`)
            problems.push(`whole names missing: ${text}`);
          const label = button.getAttribute("aria-label") ?? "";
          for (const name of recipients) {
            if (!label.includes(name))
              problems.push(`accessible name missing: ${name}`);
          }
          if (portraitTyping) {
            const b = button.getBoundingClientRect();
            const h = heading.getBoundingClientRect();
            if (b.top < h.bottom)
              problems.push("routing is not under the heading");
            if (Math.abs(b.width - el.clientWidth) > 1)
              problems.push("routing is not full width");
          }
          for (const root of [button, heading]) {
            const bounds = root.getBoundingClientRect();
            const walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
            for (let node = walk.nextNode(); node; node = walk.nextNode()) {
              if (
                !node.textContent?.trim() ||
                node.parentElement?.closest('[aria-hidden="true"]')
              )
                continue;
              // The reply label's title is cut to one line on purpose; its box,
              // not its whole text, must stay inside and clear of icons.
              const cut = node.parentElement?.closest("[data-reply-label-cut]");
              const range = document.createRange();
              range.selectNodeContents(node);
              const rects = cut
                ? [cut.getBoundingClientRect()]
                : [...range.getClientRects()];
              for (const rect of rects) {
                if (rect.width === 0) continue;
                if (
                  rect.left < bounds.left - 0.5 ||
                  rect.right > bounds.right + 0.5 ||
                  rect.top < bounds.top - 0.5 ||
                  rect.bottom > bounds.bottom + 0.5
                )
                  problems.push(
                    `text outside its control: ${node.textContent}; text ${rect.width}px in control ${bounds.width}px (left ${rect.left}, right ${rect.right}; control left ${bounds.left}, right ${bounds.right})`,
                  );
                if (
                  icons.some(
                    (icon) =>
                      Math.min(rect.right, icon.right) -
                        Math.max(rect.left, icon.left) >
                        0.5 &&
                      Math.min(rect.bottom, icon.bottom) -
                        Math.max(rect.top, icon.top) >
                        0.5,
                  )
                )
                  problems.push(`text under icon: ${node.textContent}`);
              }
              const parent = node.parentElement;
              if (
                parent &&
                !cut &&
                (parent.scrollWidth > parent.clientWidth + 1 ||
                  getComputedStyle(parent).textOverflow === "ellipsis")
              )
                problems.push(`text clipped or truncated: ${node.textContent}`);
            }
          }
          return problems;
        });
        await testInfo.attach("layout-parts", {
          body: JSON.stringify(await layout(page), null, 2),
          contentType: "application/json",
        });
        expect(
          readable,
          `whole heading and recipient text clear of icons; ${JSON.stringify(await layout(page))}`,
        ).toEqual([]);
        expect(
          questionReadable(await layout(page)),
          "question stays visible while replying",
        ).toBe("readable");
        // One line names the question; its whole text is its title.
        const heading = form.locator("[data-composer-head] label");
        await expect(heading).toHaveText(`Your reply to: ${HEADLINE}`);
        await expect(heading.locator("[data-reply-label]")).toHaveAttribute(
          "title",
          `Your reply to: ${HEADLINE}`,
        );
        await expect(box).toBeFocused();
        const send = form.getByRole("button", { name: "Send reply" });
        await expect(send).toBeEnabled();
        const sendShown = await send.evaluate((el) => {
          const rect = el.getBoundingClientRect();
          const vv = window.visualViewport;
          const hit = document.elementFromPoint(
            rect.left + rect.width / 2,
            rect.top + rect.height / 2,
          );
          return (
            rect.top >= 0 &&
            rect.bottom <=
              (vv ? vv.offsetTop + vv.height : window.innerHeight) &&
            hit !== null &&
            el.contains(hit)
          );
        });
        expect(
          sendShown,
          "Send is visible above the keyboard and uncovered",
        ).toBe(true);
        const axe = await new AxeBuilder({ page })
          .include('[data-testid="kanban-card-detail"]')
          .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
          .analyze();
        expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual(
          [],
        );
        if (zoom === 1.5)
          await expect(detail.locator("[data-card-made-by]")).toBeHidden();
        await box.blur();
        await showKeyboard(page, 0);
        await expect(detail.locator("[data-card-made-by]")).toBeVisible();
        expectBrowserErrors(errors, testInfo);
      });
    }
  }

  for (const zoom of [1, 1.5]) {
    for (const questionMode of [true, false]) {
      for (const away of questionMode ? [true] : [false, true]) {
        test(`dock resize ${zoom * 100}% ${questionMode ? "question away" : away ? "comment away" : "comment end"} keeps the reading place`, async ({
          page,
        }, testInfo) => {
          test.skip(
            !testInfo.project.name.endsWith("375x667"),
            "one phone per engine",
          );
          const errors = collectBrowserErrors(page);
          // The canonical run repeats each case in parallel; testId differs
          // per repeat where the clock may not.
          const key = `e2e-resize-${testInfo.project.name}-${zoom}-${questionMode}-${away}-${testInfo.testId}-${Date.now().toString(36)}`;
          const made = workWrite("hylla_card_create", {
            card_id: key,
            author: "e2e-orchestrator",
            column: "backlog",
            title: "Thread resize control",
            body: "Read without losing your place.",
          }) as { node_id: string };
          for (let i = 0; i < 8; i++)
            workWrites(
              [
                [
                  "hylla_card_comment",
                  {
                    card_id: key,
                    agent_id: "e2e-frontend-build-team",
                    body: `History ${i}: ${"A long history line to read. ".repeat(8)}`,
                  },
                ],
              ],
              { cardKey: key, agentId: "e2e-frontend-build-team" },
            );
          const endText = "Final comment.";
          workWrites(
            [
              [
                "hylla_card_comment",
                {
                  card_id: key,
                  agent_id: "e2e-frontend-build-team",
                  body: endText,
                },
              ],
            ],
            { cardKey: key, agentId: "e2e-frontend-build-team" },
          );
          if (questionMode)
            workWrite("hylla_question_ask", {
              card_id: key,
              author: "e2e-orchestrator",
              title: HEADLINE,
              body: "Choose the rendering for this question.",
            });
          await page.addInitScript(fakeKeyboard);
          await page.setViewportSize({
            width: Math.round(402 / zoom),
            height: Math.round(874 / zoom),
          });
          await page.goto(KANBAN_URL);
          await (await boardTile(page, made.node_id)).click();
          await mountPhoneHandling(page);
          const detail = page.getByTestId("kanban-card-detail");
          await openPinnedBox(detail);
          const box = detail.locator("[data-card-dock] textarea");
          await box.click();
          await showKeyboard(page, Math.round(405 / zoom));
          const body = detail.getByTestId("kanban-card-body");
          const end = body.getByText(endText, { exact: true });
          // The thread is read after the card opens; scrolled before its
          // comments are drawn, there is no place to keep.
          await expect(end).toBeAttached();
          if (away) {
            await body.evaluate((el) => {
              el.scrollTop = Math.max(
                0,
                (el.scrollHeight - el.clientHeight) / 2,
              );
            });
          } else {
            await end.scrollIntoViewIfNeeded();
            await expect(end).toBeInViewport({ ratio: 1 });
          }
          const before = await body.evaluate((el) => ({
            top: el.scrollTop,
            height: el.clientHeight,
            distance: el.scrollHeight - el.clientHeight - el.scrollTop,
          }));
          if (away) expect(before.distance).toBeGreaterThan(100);
          else expect(before.distance).toBeLessThanOrEqual(1);
          await page.keyboard.type("Unsent.\nSecond line.");
          await expect
            .poll(() => body.evaluate((el) => el.clientHeight))
            .toBeLessThan(before.height);
          if (away)
            expect(await body.evaluate((el) => el.scrollTop)).toBeCloseTo(
              before.top,
              0,
            );
          else {
            await expect(end).toBeInViewport({ ratio: 1 });
            expect(
              await body.evaluate(
                (el) => el.scrollHeight - el.clientHeight - el.scrollTop,
              ),
            ).toBeLessThanOrEqual(1);
          }
          await page.screenshot({
            path: testInfo.outputPath("thread-resize-control.png"),
          });
          expectBrowserErrors(errors, testInfo);
        });
      }
    }
  }

  for (const extraPhone of [false, true]) {
    test(`reply recipients stay visible with none or two picked while typing${extraPhone ? " at 390" : ""}`, async ({
      page,
    }, testInfo) => {
      const errors = collectBrowserErrors(page);
      const viewport = testInfo.project.use.viewport;
      if (viewport == null) throw new Error("project has no viewport");
      const phone = viewport.width < 768;
      test.skip(
        extraPhone && !phone,
        "390 control runs only in phone projects",
      );
      // The pickers offer only the names an agent holds now and the
      // defaults, so the second name is a session this case holds, as long
      // as the asker's name it stands for. Held before the page reads the
      // board, so the page's first read offers it.
      const other = `e2e-asker-${caseLetters(testInfo, 6)}`;
      await hold([other]);
      const card = await longCard(
        page,
        testInfo,
        extraPhone ? "recipients390" : "recipients",
      );
      if (extraPhone) await page.setViewportSize({ width: 390, height: 844 });
      const { detail, box } = await open(page, card, phone);
      if (phone) await showKeyboard(page, 304);
      await box.fill("An unsent reply.");
      const form = detail.getByTestId("kanban-answer-form");
      const picker = form.locator(
        '[data-testid="composer-to-line"]:visible, [data-testid="composer-to-folded"]:visible, [data-testid="composer-to-add"]:visible',
      );
      for (const picked of [[], [other, "orch"]]) {
        expectBrowserErrors(errors, testInfo, `before picker ${picked.length}`);
        await picker.click();
        const choices = page.getByRole("menuitemcheckbox");
        for (let i = 0; i < (await choices.count()); i += 1) {
          const choice = choices.nth(i);
          const name = (await choice.textContent())?.trim() ?? "";
          if (
            ((await choice.getAttribute("aria-checked")) === "true") !==
            picked.includes(name)
          )
            await choice.click();
        }
        await page.keyboard.press("Escape");
        await expect(page.getByRole("menu")).toHaveCount(0);
        await box.focus();
        const routing = form.locator(
          '[data-testid="composer-to-line"]:visible, [data-testid="composer-to"]:visible',
        );
        await expect(routing).toHaveCount(1);
        await expect
          .poll(async () =>
            JSON.parse(
              (await routing.getAttribute("data-recipients")) ?? "null",
            ).sort(),
          )
          .toEqual([...picked].sort());
        await expect(routing).toBeInViewport({ ratio: 1 });
        expectBrowserErrors(errors, testInfo, `after picker ${picked.length}`);
        await page.screenshot({
          path: testInfo.outputPath(
            `reply-to-${picked.length}-${testInfo.project.name}.png`,
          ),
        });
        const axe = await new AxeBuilder({ page })
          .include('[data-testid="kanban-card-detail"]')
          .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
          .analyze();
        expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual(
          [],
        );
      }
      if (phone) {
        await box.blur();
        await showKeyboard(page, 0);
      }
      await detail.getByTestId("kanban-card-head-toggle").click();
      const cardRouting = detail.getByRole("button", {
        name: "Change who gets this card",
      });
      await cardRouting.click();
      const editor = page.getByRole("dialog", { name: "Who gets this card" });
      await expect(editor).toBeVisible();
      await expect(editor.locator(":focus")).toHaveCount(1);
      const editorAxe = await new AxeBuilder({ page })
        .include('[role="dialog"]')
        .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
        .analyze();
      expect(
        editorAxe.violations,
        JSON.stringify(editorAxe.violations, null, 2),
      ).toEqual([]);
      const cancel = editor.getByRole("button", {
        name: "Cancel",
        exact: true,
      });
      await cancel.focus();
      await expect(cancel).toBeInViewport({ ratio: 1 });
      await page.screenshot({
        path: testInfo.outputPath(
          `card-routing-open-${testInfo.project.name}.png`,
        ),
      });
      await page.keyboard.press("Escape");
      await expect(editor).toBeHidden();
      await expect(cardRouting).toBeFocused();
      await cardRouting.click();
      await editor.getByRole("button", { name: "Cancel", exact: true }).click();
      await expect(editor).toBeHidden();
      await expect(cardRouting).toBeFocused();
      await page.screenshot({
        path: testInfo.outputPath(
          `card-routing-closed-${testInfo.project.name}.png`,
        ),
      });
      expectBrowserErrors(errors, testInfo);
    });
  }

  /**
   * Someone else answers the question while an answer is being typed above
   * the keyboard. The answer is put above the box and pushes it down: without
   * care the box, the lines saying what became of the text and the buttons
   * under them all end up below the keyboard.
   *
   * A zoomed phone: an iPhone 17 Pro at 150% lays its page out 268 px wide.
   * The card is this case's own, so the long card is never answered.
   */
  test("a question closed by someone else while an answer is typed keeps the box and what it says above the keyboard", async ({
    page,
  }, testInfo) => {
    test.skip(
      !testInfo.project.name.endsWith("375x667"),
      "sets its own phone size; one project per engine runs it",
    );
    test.setTimeout(90_000);
    const errors = collectBrowserErrors(page);
    const ASKED = "Which padding?";
    const TYPED = "Four pixels on every side.";
    // The canonical run repeats each case in parallel; testId differs per
    // repeat where the clock may not.
    const key = `e2e-closed-typing-${testInfo.project.name}-${testInfo.testId}-${Date.now().toString(36)}`;
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: "e2e-orchestrator",
      column: "backlog",
      title: "Closed while typing",
      body: "Minted by board-answer-header.spec.ts.",
    }) as { node_id: string };
    const asked = workWrite("hylla_question_ask", {
      card_id: key,
      author: "e2e-orchestrator",
      title: ASKED,
      body: "Say how the strip should be padded.",
    }) as { node_id: string };

    const ZOOM = 1.5;
    await page.setViewportSize({
      width: Math.round(402 / ZOOM),
      height: Math.round(874 / ZOOM),
    });
    await page.addInitScript(fakeKeyboard);
    await page.goto(KANBAN_URL);
    await page.evaluate((z) => {
      document.documentElement.style.setProperty("--app-zoom", String(z));
    }, ZOOM);
    const opener = await boardTile(page, card.node_id);
    await expect(opener).toBeVisible({ timeout: 30_000 });
    await opener.click();
    await mountPhoneHandling(page);
    const detail = page.getByTestId("kanban-card-detail");
    const box = detail.getByRole("textbox", {
      name: `Your reply to: ${ASKED}`,
    });
    await openPinnedBox(detail);
    await box.click();
    await expect(box).toBeFocused();
    await showKeyboard(page, Math.round(336 / ZOOM));
    await page.keyboard.type(TYPED);

    /**
     * How far the box's top and the form's last button lie outside what shows.
     * The last button, not the form: on this desktop page a shortcut line
     * wraps under Send, and the phone build, which has no keys to name, never
     * renders it.
     */
    const outside = () =>
      page.evaluate(() => {
        const panel = document.querySelector(
          '[data-testid="kanban-card-detail"]',
        );
        const form = panel?.querySelector('[data-testid="kanban-answer-form"]');
        // The pinned box's own area, which scrolls if what it holds outgrows it.
        const dock = form?.closest("[data-card-dock]");
        const field = form?.querySelector("textarea");
        const buttons = form?.querySelectorAll("button");
        const last = buttons?.[buttons.length - 1];
        if (!dock || !form || !field || !last) throw new Error("no reply form");
        const vv = window.visualViewport;
        const keyboardTop = vv ? vv.offsetTop + vv.height : window.innerHeight;
        const shown = dock.getBoundingClientRect();
        return {
          above: Math.max(0, shown.top - field.getBoundingClientRect().top),
          below: Math.max(
            0,
            last.getBoundingClientRect().bottom -
              Math.min(shown.bottom, keyboardTop),
          ),
        };
      });
    expect(await outside(), "typing: the box is in view").toEqual({
      above: 0,
      below: 0,
    });

    workWrite("hylla_question_answer", {
      question_id: asked.node_id,
      author: "e2e-orchestrator",
      body: "Withdrawn. The strip's padding was decided on another card, and this question is closed.",
    });

    const closed = detail.getByTestId("kanban-answer-closed");
    await expect(closed).toBeAttached({ timeout: 15_000 });
    await expect
      .poll(async () => {
        const at = await outside();
        return Math.max(at.above, at.below);
      })
      .toBeLessThanOrEqual(0.5);
    // On screen as a person sees it, not only inside the scroller's box.
    await expect(closed).toBeInViewport({ ratio: 1 });
    await expect(box).toBeInViewport({ ratio: 1 });
    await expect(
      detail.getByRole("button", { name: "Copy my text" }),
    ).toBeInViewport({ ratio: 1 });
    await expect(box).toHaveValue(TYPED);
    await expect(box).toBeFocused();
    await page.screenshot({
      path: testInfo.outputPath(
        `closed-while-typing-${testInfo.project.name}.png`,
      ),
    });
    expectBrowserErrors(errors, testInfo);
  });

  test("an unsent answer is kept through closing the card and reloading the page, until it is deleted", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const card = await longCard(page, testInfo, "draft-reload");
    const { detail, box } = await open(page, card, false);
    const typed = "Half an answer,\nwritten before the link dropped.";
    const oneLine = (await box.boundingBox())?.height ?? 0;
    expect(oneLine, "the box starts as one line").toBeLessThanOrEqual(52);
    await page.keyboard.type(typed);
    await expect(box).toHaveValue(typed);

    // Closed and opened again: the text is where it was left, shown whole
    // once the person opens the box.
    await page.keyboard.press("Escape");
    await expect(detail).toBeHidden();
    await (await boardTile(page, card.id, { column: card.column })).click();
    await openPinnedBox(detail);
    await expect(box).toHaveValue(typed);
    expect((await box.boundingBox())?.height ?? 0).toBeGreaterThan(oneLine);

    // The page gone and back, as the app is after a relaunch.
    await page.reload();
    await (await boardTile(page, card.id, { column: card.column })).click();
    await openPinnedBox(detail);
    await expect(box).toHaveValue(typed);
    await box.click();
    await page.screenshot({
      path: testInfo.outputPath(`draft-kept-${testInfo.project.name}.png`),
    });

    // Deleting it is the developer's own to do, and it stays deleted.
    await page.keyboard.press("ControlOrMeta+A");
    // A box is kept once the store has answered, as the app's own quit waits
    // for; a page ended sooner takes the unanswered write with it.
    const emptied = page.waitForResponse(
      (r) => r.url().includes("/recovery_write") && r.ok(),
    );
    await page.keyboard.press("Backspace");
    await expect(box).toHaveValue("");
    await emptied;
    await page.reload();
    await (await boardTile(page, card.id, { column: card.column })).click();
    await openPinnedBox(detail);
    await expect(box).toHaveValue("");
    await expect
      .poll(async () => (await box.boundingBox())?.height ?? 0)
      .toBeCloseTo(oneLine, 0);
    expectBrowserErrors(errors, testInfo);
  });

  test("a long question scrolls under the one bar, which only a press on the title opens or folds, without moving the text", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const card = await longCard(page, testInfo, "scroll-header");
    const { detail, question } = await open(page, card, false);
    await question.getByRole("button", { name: /^Show full question/ }).click();
    const shot = (step: string) =>
      page.screenshot({
        path: testInfo.outputPath(
          `header-scroll-${step}-${testInfo.project.name}.png`,
        ),
      });
    // Room to read on by the whole wheel below: the seeded question is
    // long enough on every project, and Details touching the header
    // (DL-610 item 2) leaves no padding above it to count.
    const READ = 250;
    await expect
      .poll(async () => (await layout(page)).scrollable)
      .toBeGreaterThan(READ);
    // Opened as the card opened: folded (DL-605 item 3).
    expect((await layout(page)).head).toBe("hidden");
    await shot("1-top");

    /** A line of the question, to see whether the header moves the text. */
    const markTop = () =>
      detail
        .getByTestId("kanban-card-body")
        .locator("[data-fold-body]:not([hidden])")
        .first()
        .evaluate((el) => el.getBoundingClientRect().top);

    // Reading on down and back up moves the text by what was scrolled, and
    // leaves the header as the person left it.
    const before = await markTop();
    await wheel(page, READ);
    await expect
      .poll(async () => Math.abs(before - (await markTop()) - READ))
      .toBeLessThanOrEqual(2);
    await wheel(page, -80);
    await expect
      .poll(async () => Math.abs(before - (await markTop()) - (READ - 80)))
      .toBeLessThanOrEqual(2);
    expect((await layout(page)).head).toBe("hidden");
    await shot("2-scrolled");

    // A press on the title opens it, and the line being read stays where
    // it is; scrolling on leaves it open; a press folds it again.
    const down = await markTop();
    await detail.getByTestId("kanban-card-head-toggle").click();
    await expect.poll(async () => (await layout(page)).head).toBe("shown");
    await shot("3-open");
    expect(Math.abs((await markTop()) - down)).toBeLessThanOrEqual(2);
    await wheel(page, 120);
    await page.waitForTimeout(200);
    expect((await layout(page)).head).toBe("shown");
    const again = await markTop();
    await detail.getByTestId("kanban-card-head-toggle").click();
    await expect.poll(async () => (await layout(page)).head).toBe("hidden");
    expect(Math.abs((await markTop()) - again)).toBeLessThanOrEqual(2);
    expect((await layout(page)).backShown).toBe(true);
    expectBrowserErrors(errors, testInfo);
  });

  test("Delete is in the one ⋯ at the right of the bar, after Back and the title, and one tap deletes nothing", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const card = await longCard(page, testInfo, "delete-dialog");
    const { detail } = await open(page, card, false);
    // The one bar: Back, the title, then the card's one ⋯ at the right, on
    // every size (DL-607, DL-610 item 1).
    const headerKeys = detail
      .locator('[data-slot="card-header"]')
      .getByRole("button");
    const names = ["Card actions"];
    await expect(headerKeys).toHaveCount(2 + names.length);
    await expect(headerKeys.nth(0)).toHaveAccessibleName("Back");
    await expect(headerKeys.nth(1)).toHaveAccessibleName(card.title);
    for (const [i, name] of names.entries())
      await expect(headerKeys.nth(2 + i)).toHaveAccessibleName(name);
    await expect(page.locator("[data-board-header]")).toHaveCount(0);
    const del = headerKeys.nth(1 + names.length);
    expect(
      (await del.boundingBox())?.height ?? 0,
      "a 44pt target",
    ).toBeGreaterThanOrEqual(44);
    await page.screenshot({
      path: testInfo.outputPath(`delete-place-${testInfo.project.name}.png`),
    });

    // One tap asks (on a phone, one on the Actions menu's Delete…); it
    // deletes nothing.
    await del.click();
    await page
      .getByRole("menu")
      .getByRole("menuitem", { name: "Delete…" })
      .click();
    const ask = page.getByRole("alertdialog", {
      name: `Delete “${card.title}”?`,
    });
    await expect(ask).toBeVisible();
    expect(
      (await board(page)).free_cards.some((c) => c.id === card.id),
      "one tap deletes nothing",
    ).toBe(true);
    await expect(ask).toContainText("You lose the card.");
    await expect(ask).toContainText(
      "Its questions, replies, comments and outcomes go with it.",
    );
    await expect(ask).toContainText("On it now: 1 question (1 still open).");
    await expect(ask).toContainText("This can't be undone.");
    const cancel = ask.getByRole("button", { name: "Cancel" });
    const confirm = ask.getByRole("button", { name: "Delete card" });
    // The safe choice holds focus, so Enter alone never deletes.
    await expect(cancel).toBeFocused();
    for (const button of [cancel, confirm]) {
      // Polled: the dialog grows to its size as it opens.
      await expect
        .poll(async () => (await button.boundingBox())?.height ?? 0, {
          message: "a 44pt target",
        })
        .toBeGreaterThanOrEqual(44);
    }
    // The filled button is the safe one; the one that destroys is outlined.
    await expect(cancel).toHaveAttribute("data-variant", "default");
    await expect(confirm).toHaveAttribute("data-variant", "outline");
    const axe = await new AxeBuilder({ page })
      .include('[data-testid="kanban-card-detail"]')
      .include('[role="alertdialog"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await page.screenshot({
      path: testInfo.outputPath(`delete-ask-${testInfo.project.name}.png`),
    });

    // Escape cancels, and the card is still there.
    await page.keyboard.press("Escape");
    await expect(ask).toBeHidden();
    await expect(detail).toBeVisible();
    expect(
      (await board(page)).free_cards.some((c) => c.id === card.id),
      "Escape deletes nothing",
    ).toBe(true);
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expectBrowserErrors(errors, testInfo);
  });

  test("a column shows its declared words, never its id", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const viewport = testInfo.project.use.viewport;
    if (viewport == null) throw new Error("the project declares no viewport");
    const size = `${viewport.width}x${viewport.height}`;
    const card = (await board(page)).free_cards.find(
      (c) => c.id.includes("/e2e-long-") && c.id.endsWith(`-${size}`),
    );
    if (card === undefined) throw new Error(`no long card seeded for ${size}`);
    const declared = (await board(page)).columns.find(
      (c) => c.name === card.column,
    );
    expect(card.column).toBe("waiting_on_human");
    expect(declared?.label, "the declaration carries the words").toBe(
      "Waiting on you",
    );

    await page.goto(KANBAN_URL);
    const column = page.locator(`[data-column="${card.column}"]`);
    await expect(column).toBeVisible({ timeout: 30_000 });
    await expect(column).toHaveAccessibleName("Waiting on you");
    await expect(column.locator("[data-column-label]")).toHaveText(
      "Waiting on you",
    );
    // No column on the board is headed by an id with an underscore in it.
    // Other specs add columns of their own while this runs, so the shipped
    // ones are checked in their order among whatever else is there.
    const heads = await page
      .locator("[data-column] [data-column-label]")
      .allTextContents();
    const shipped = [
      "Backlog",
      "Ready",
      "Running",
      "Blocked",
      "Waiting on you",
      "Failed",
      "Skipped",
      "Done",
      "Drafts",
    ];
    expect(heads.filter((h) => shipped.includes(h))).toEqual(shipped);
    expect(
      heads.filter((h) => h.includes("_")),
      "no column headed by its id",
    ).toEqual([]);
    await column.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: testInfo.outputPath(
        `column-label-board-${testInfo.project.name}.png`,
      ),
    });

    await (await boardTile(page, card.id, { column: card.column })).click();
    const detail = page.getByTestId("kanban-card-detail");
    await expect(detail.locator('[data-slot="card-description"]')).toHaveText(
      "In Waiting on you",
    );
    await expect(page.getByText("waiting_on_human")).toHaveCount(0);
    await page.screenshot({
      path: testInfo.outputPath(
        `column-label-card-${testInfo.project.name}.png`,
      ),
    });
    expectBrowserErrors(errors, testInfo);
  });

  for (const mode of ["light", "dark"] as const) {
    for (const blank of [false, true]) {
      test(`an edited waiting card shows its current words once (${mode}${blank ? ", blank body" : ""})`, async ({
        page,
      }, testInfo) => {
        const errors = collectBrowserErrors(page);
        await page.emulateMedia({ colorScheme: mode });
        await page.addInitScript((theme) => {
          localStorage.setItem("hylla-ui-theme-shadow", theme);
        }, mode);
        const stamp = `${mode}-${blank ? "blank" : "body"}-${testInfo.project.name}-${testInfo.workerIndex}-${testInfo.repeatEachIndex}-${Date.now().toString(36)}`;
        const oldTitle = `Before editing ${stamp}`;
        const oldBody = "The first copy of the question.";
        const title = `After editing ${stamp}`;
        const body = blank ? "" : "The current choice, shown only once.";
        const card = workWrite("hylla_card_create", {
          card_id: `e2e-edited-question-${stamp}`,
          author: "e2e-orchestrator",
          column: "waiting_on_human",
          title: oldTitle,
          body: oldBody,
        }) as { node_id: string };
        await page.goto(KANBAN_URL);
        const opener = await boardTile(page, card.node_id);
        await expect(opener).toBeVisible();
        workWrite("hylla_card_edit", {
          card_key: `e2e-edited-question-${stamp}`,
          author: "e2e-orchestrator",
          title,
          body,
        });
        await expect(opener).toBeVisible();
        await page.reload();
        await expect(opener).toBeAttached();
        await opener.scrollIntoViewIfNeeded();
        await opener.click();
        const detail = page.getByTestId("kanban-card-detail");
        await expect(detail.getByText(title, { exact: true })).toHaveCount(1);
        if (!blank) {
          // The edit's line is history, not a comment, so the card opens on
          // its Details.
          await expect(
            detail.getByRole("button", { name: "Hide details", exact: true }),
          ).toBeVisible();
          await expect(detail.getByText(body, { exact: true })).toHaveCount(1);
          await expect(detail.getByText(body, { exact: true })).toBeVisible();
        }
        await expect(detail.getByText(oldTitle, { exact: true })).toHaveCount(
          0,
        );
        await expect(detail.getByText(oldBody, { exact: true })).toHaveCount(0);
        // The edit's line is in the card's history, once, never its thread.
        await detail
          .getByRole("button", { name: "Show history, 1 change", exact: true })
          .click();
        const renamed = detail
          .getByTestId("kanban-history")
          .locator("[data-history-id]")
          .filter({
            hasText: `Renamed from “${oldTitle}” to “${title}” and edited the text.`,
          });
        await expect(renamed).toHaveCount(1);
        await expect(renamed).toBeVisible();
        await expect(detail.getByTestId("kanban-thread")).toHaveCount(0);
        await expect(
          detail.getByText("Full question", { exact: true }),
        ).toHaveCount(0);
        await expect(detail.getByRole("listitem", { name: title })).toHaveCount(
          1,
        );
        const audit = await new AxeBuilder({ page })
          .include('[data-testid="kanban-card-detail"]')
          .withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"])
          .analyze();
        expect(
          audit.violations,
          JSON.stringify(audit.violations, null, 2),
        ).toEqual([]);
        await page.screenshot({
          path: testInfo.outputPath(
            `edited-question-${mode}-${blank ? "blank" : "body"}-${testInfo.project.name}.png`,
          ),
        });
        expectBrowserErrors(errors, testInfo);
      });
    }
  }

  /** The card supplies the question's words, so the reply box must not repeat them. It is never answered. */
  test("a question asked in the card's own words shows once, with one reply box", async ({
    page,
  }, testInfo) => {
    const errors = collectBrowserErrors(page);
    const project = testInfo.project.name;
    // The canonical run repeats each case in parallel; testId differs per
    // repeat where the clock may not.
    const key = `e2e-own-words-${project}-${testInfo.testId}-${Date.now().toString(36)}`;
    const TITLE = `Pick the retry policy ${project}`;
    const BODY = "The embedding step fails loud when the provider is down.";
    // Made in the needs-you column, the card raises its own question: the
    // card's title, the card's text. A question asked of it keeps its words.
    const card = workWrite("hylla_card_create", {
      card_id: key,
      author: "e2e-orchestrator",
      column: "waiting_on_human",
      title: TITLE,
      body: BODY,
    }) as { node_id: string };

    await page.goto(KANBAN_URL);
    const opener = await boardTile(page, card.node_id);
    await expect(opener).toBeAttached({ timeout: 30_000 });
    await opener.scrollIntoViewIfNeeded();
    await opener.click();
    const detail = page.getByTestId("kanban-card-detail");
    const question = detail.getByRole("listitem", { name: TITLE });
    await expect(question).toContainText("Question · Open");
    await expect(
      detail.getByText("The card above is the question."),
    ).toHaveCount(0);
    // No fold over nothing: its reply box is the one pinned below. Its
    // details stay on request, as every entry's are, under a name of their
    // own.
    await expect(
      question.getByRole("button", { name: /^(Show|Hide) question by/ }),
    ).toHaveCount(0);
    await expect(
      question.getByRole("button", { name: /^Details of question by/ }),
    ).toHaveCount(1);
    // The one pinned box does not restate the question, and is heard as
    // replying to the card's title.
    const box = detail.getByRole("textbox", {
      name: `Your reply to: ${TITLE}`,
    });
    // Folded as the card opens (DL-605 item 3); the person opens it.
    await expect(box).toBeHidden();
    await openPinnedBox(detail);
    await expect(box).toBeVisible();
    const form = detail.getByTestId("kanban-answer-form");
    await expect(form).not.toContainText("Reply to");
    await expect(form).toContainText("Your reply");
    await expect(detail.getByRole("textbox")).toHaveCount(1);
    // Nothing copied: one title, one Details.
    await expect(detail.getByText(TITLE, { exact: true })).toHaveCount(1);
    // Details and no comment: it opens with Details open (DL-613).
    await expect(
      detail.getByRole("button", { name: "Hide details" }),
    ).toHaveAttribute("aria-expanded", "true");
    await expect(detail.getByText(BODY, { exact: true })).toHaveCount(1);
    await expect(detail.getByText(BODY, { exact: true })).toBeVisible();
    const axe = await new AxeBuilder({ page })
      .include('[data-testid="kanban-card-detail"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await question.scrollIntoViewIfNeeded();
    await page.screenshot({
      path: testInfo.outputPath(`own-words-${project}.png`),
    });
    expectBrowserErrors(errors, testInfo);
  });
});
