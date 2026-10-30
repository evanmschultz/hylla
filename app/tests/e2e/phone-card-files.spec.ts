import type { CDPSession, Locator, Page, TestInfo } from "@playwright/test";
import { scan } from "./a11y-scan";
import { picture } from "./picture";
import { expect, test } from "./strict-page";
import { installTauriStub } from "./tauri-stub";

/**
 * A CARD'S FILES ON THE PHONE (DL-662, DL-664, DL-677), driven with a finger
 * in a real browser at an iPhone's size, with and without its notch:
 *
 * - a tap on a card's file opens it where every file opens, truly full
 *   screen: edge to edge, over the app's own bars, with no frame;
 * - a single tap shows or hides the controls, which float over the file and
 *   never take room from it; a double tap zooms instead;
 * - zoom is a pinch and a double tap; there are no zoom buttons;
 * - a sideways swipe, or Previous and Next, turns through every kind of file
 *   in the order the card lists them, saying "N of M";
 * - a zoomed picture pans first and turns the page only from its edge;
 * - a swipe back from the first file, the back arrow, or the back swipe from
 *   the left edge returns to the card where it was scrolled;
 * - "Mark up" is with the picture and the PDF, not the text;
 * - a PDF, a Markdown file and a code file open in the app's own viewers and
 *   can be searched, each hit marked and counted "N of M".
 *
 * The touches are the browser's own (Chrome's input pipeline, so a drag pans
 * a view as a finger does), which only Chromium offers a page; the finger on
 * WebKit is seen on the simulator. The phone is the app's own file list,
 * editor and Markdown stacks, tab trail and card-file open
 * (`mount/cardFiles.tsx`); what the card hands the open on the phone build is
 * held by `KanbanCardDetail.phoneFiles.test.tsx`.
 */

test.use({ hasTouch: true });
test.describe.configure({ timeout: 120_000 });

function chromiumPhoneOnly(info: TestInfo): void {
  test.skip(
    info.project.name !== "mobile-375x667",
    "a finger needs Chromium's touch input; judged once, at the phone's sizes",
  );
}

async function mount(
  page: Page,
  notch: boolean,
  turnMs = 0,
  set: "three" | "four" | "long" = "three",
): Promise<void> {
  await installTauriStub(page);
  await page.goto("/kanban.html", { waitUntil: "load" });
  await page.addScriptTag({
    type: "module",
    content: `import { mountCardFiles } from "/tests/e2e/mount/cardFiles.tsx"; mountCardFiles(${notch}, ${JSON.stringify(set)}, ${turnMs});`,
  });
  await expect(page.getByTestId("phone-card")).toBeVisible({ timeout: 30_000 });
  await page.evaluate(() => document.fonts.ready);
}

type Point = { x: number; y: number };

/**
 * One finger down at `from`, slid to `to`, and lifted: the browser's own
 * touch. `landed` runs once the finger is down, before it moves.
 */
async function drag(
  page: Page,
  from: Point,
  to: Point,
  landed?: () => Promise<void>,
): Promise<void> {
  const cdp: CDPSession = await page.context().newCDPSession(page);
  const at = (p: Point) => [{ x: p.x, y: p.y, id: 1 }];
  await cdp.send("Input.dispatchTouchEvent", {
    type: "touchStart",
    touchPoints: at(from),
  });
  await landed?.();
  const steps = 12;
  for (let i = 1; i <= steps; i += 1) {
    await cdp.send("Input.dispatchTouchEvent", {
      type: "touchMove",
      touchPoints: at({
        x: from.x + ((to.x - from.x) * i) / steps,
        y: from.y + ((to.y - from.y) * i) / steps,
      }),
    });
  }
  await cdp.send("Input.dispatchTouchEvent", {
    type: "touchEnd",
    touchPoints: [],
  });
  await cdp.detach();
}

/**
 * Two fingers spread apart around `at`, from `from` to `to` px apart: the
 * browser's own pinch, through Chrome's input pipeline.
 */
async function pinch(
  page: Page,
  at: Point,
  from = 60,
  to = 160,
): Promise<void> {
  const cdp: CDPSession = await page.context().newCDPSession(page);
  const fingers = (gap: number) => [
    { x: at.x - gap / 2, y: at.y, id: 1 },
    { x: at.x + gap / 2, y: at.y, id: 2 },
  ];
  await cdp.send("Input.dispatchTouchEvent", {
    type: "touchStart",
    touchPoints: fingers(from),
  });
  const steps = 10;
  for (let i = 1; i <= steps; i += 1) {
    await cdp.send("Input.dispatchTouchEvent", {
      type: "touchMove",
      touchPoints: fingers(from + ((to - from) * i) / steps),
    });
  }
  await cdp.send("Input.dispatchTouchEvent", {
    type: "touchEnd",
    touchPoints: [],
  });
  await cdp.detach();
}

/**
 * A tap with a finger on `target`, once it holds still: two taps close
 * together read as a double tap, which takes the second.
 */
async function tap(page: Page, target: Locator): Promise<void> {
  await page.waitForTimeout(350);
  await target.tap();
}

/** The card's file on show: its view, named by the file. */
const file = (page: Page, name: string) =>
  page.getByRole("region", { name, exact: true });
const card = (page: Page) => page.getByTestId("phone-card");
const cardBody = (page: Page) => page.getByTestId("phone-card-body");

async function showing(page: Page, name: string, n: string): Promise<Locator> {
  const view = file(page, name);
  await expect(view).toBeVisible();
  await expect(view.getByTestId("card-file-position")).toHaveText(
    `${name}, ${n}`,
  );
  return view;
}

/** A single tap on the middle of the file: its controls show or hide. */
async function tapFile(page: Page, view: Locator): Promise<void> {
  const box = await view.getByTestId("card-file-body").boundingBox();
  if (!box) throw new Error("no file view");
  await page.waitForTimeout(350);
  await page.touchscreen.tap(box.x + box.width / 2, box.y + box.height / 2);
}

/** The controls on show, by a tap on the file when they are hidden. */
async function reveal(page: Page, view: Locator): Promise<void> {
  if ((await view.getAttribute("data-controls")) !== "shown") {
    await tapFile(page, view);
  }
  await expect(view).toHaveAttribute("data-controls", "shown");
  // Their fade in done, so a press lands on them.
  await page.waitForTimeout(200);
}

/** A swipe across the middle of `view`, leftwards (next) or rightwards. */
async function swipe(
  page: Page,
  view: Locator,
  way: "next" | "previous",
): Promise<void> {
  const box = await view.getByTestId("card-file-body").boundingBox();
  if (!box) throw new Error("no file view");
  const y = box.y + box.height / 2;
  const left = box.x + box.width * 0.2;
  const right = box.x + box.width * 0.8;
  if (way === "next") await drag(page, { x: right, y }, { x: left, y });
  else await drag(page, { x: left, y }, { x: right, y });
}

async function inView(target: Locator, within: Locator): Promise<boolean> {
  const [t, w] = await Promise.all([
    target.boundingBox(),
    within.boundingBox(),
  ]);
  return (
    t !== null && w !== null && t.y >= w.y && t.y + t.height <= w.y + w.height
  );
}

/** Scrolls the card with a finger until its picture is in view. */
async function scrollToFiles(page: Page): Promise<number> {
  const thumb = page.getByRole("button", {
    name: "Open linked file tall-picture.png",
  });
  const box = await cardBody(page).boundingBox();
  if (!box) throw new Error("no card");
  for (let i = 0; i < 8 && !(await inView(thumb, cardBody(page))); i += 1) {
    await drag(
      page,
      { x: box.x + box.width / 2, y: box.y + box.height * 0.8 },
      { x: box.x + box.width / 2, y: box.y + box.height * 0.3 },
    );
    await page.waitForTimeout(150);
  }
  expect(await inView(thumb, cardBody(page)), "the picture in view").toBe(true);
  const top = await atRest(page);
  expect(top, "the card scrolled").toBeGreaterThan(0);
  return top;
}

/** A flick coasts on after the finger lifts: where the card came to rest. */
async function atRest(page: Page): Promise<number> {
  let top = -1;
  for (let i = 0; i < 40; i += 1) {
    const now = await cardBody(page).evaluate((el) => el.scrollTop);
    if (now === top) break;
    top = now;
    await page.waitForTimeout(150);
  }
  return top;
}

async function backAtTheCard(page: Page, scrolled: number): Promise<void> {
  await expect(card(page)).toBeVisible();
  expect(await cardBody(page).evaluate((el) => el.scrollTop)).toBe(scrolled);
}

/** The file's view covers the whole screen, the app's tab bar included. */
async function wholeScreen(page: Page, view: Locator): Promise<void> {
  const size = page.viewportSize();
  if (!size) throw new Error("no viewport");
  await expect
    .poll(() => view.getByTestId("card-file-body").boundingBox())
    .toEqual({ x: 0, y: 0, width: size.width, height: size.height });
  // What is under a finger at the tab bar's place is the file, not the bar.
  const over = await page.evaluate(() => {
    const bar = document.querySelector('[data-testid="phone-tab-bar"]');
    const box = bar?.getBoundingClientRect();
    if (!box) return "no bar";
    const hit = document.elementFromPoint(
      box.x + box.width / 2,
      box.y + box.height / 2,
    );
    return hit?.closest('[data-testid="phone-tab-bar"]') ? "bar" : "file";
  });
  expect(over, "the file over the tab bar").toBe("file");
}

test("a card's files open truly full screen, a tap shows the controls, and they turn with a finger, at 375 x 667", async ({
  page,
}, info) => {
  chromiumPhoneOnly(info);
  await page.setViewportSize({ width: 375, height: 667 });
  await mount(page, false);
  const scrolled = await scrollToFiles(page);
  await picture(page, info, "look-375-1-card");

  // A tap on the picture opens it over the whole phone, controls hidden.
  await tap(
    page,
    page.getByRole("button", { name: "Open linked file tall-picture.png" }),
  );
  let view = await showing(page, "tall-picture.png", "1 of 3");
  const img = view.getByRole("img", { name: "tall-picture.png" });
  await expect(img).toBeVisible();
  await expect(view).toHaveAttribute("data-controls", "hidden");
  await wholeScreen(page, view);
  // Pinch and double tap alone: no zoom buttons, no Full screen, no frame.
  for (const name of ["Zoom in", "Zoom out", "Fit", "Full screen"]) {
    await expect(view.getByRole("button", { name, exact: true })).toHaveCount(
      0,
    );
  }
  expect(
    await img.evaluate((el) => {
      const s = getComputedStyle(el);
      return [s.borderTopWidth, s.boxShadow, s.borderRadius];
    }),
  ).toEqual(["0px", "none", "0px"]);
  await picture(page, info, "look-375-2-picture-edge-to-edge");

  // A tap shows the controls over the file; the file keeps its box.
  const before = await view.getByTestId("card-file-body").boundingBox();
  await reveal(page, view);
  expect(await view.getByTestId("card-file-body").boundingBox()).toEqual(
    before,
  );
  await expect(
    view.getByRole("button", { name: "Mark up tall-picture.png" }),
  ).toBeVisible();
  await picture(page, info, "look-375-3-picture-controls");
  expect(
    (await scan(page, '[data-testid="phone-file"]')).map(
      (v) => `${v.id}: ${v.help}`,
    ),
  ).toEqual([]);
  // Another tap hides them again.
  await tapFile(page, view);
  await expect(view).toHaveAttribute("data-controls", "hidden");

  // A swipe turns to the next file in the card's order: the PDF.
  await swipe(page, view, "next");
  view = await showing(page, "twelve-pages.pdf", "2 of 3");
  await expect(view.getByTestId("editor-pdf")).toBeVisible();
  await expect(view.locator('[aria-label^="Page 1 of 12"]')).toBeVisible({
    timeout: 30_000,
  });
  await reveal(page, view);
  await expect(
    view.getByRole("button", { name: "Mark up twelve-pages.pdf" }),
  ).toBeVisible();
  // The PDF's own controls hold only where the reader is.
  await expect(view.getByTestId("pdf-page-count")).toHaveText("Page 1 of 12");
  await expect(view.getByRole("button", { name: "Zoom in" })).toHaveCount(0);
  await picture(page, info, "look-375-4-pdf");

  // Next, by a tap, to the text, which the app's own editor shows.
  await tap(page, view.getByRole("button", { name: "Next file" }));
  view = await showing(page, "notes.txt", "3 of 3");
  await expect(view.locator(".cm-content")).toContainText(
    "Things to check on the phone",
  );
  await expect(view.getByRole("button", { name: /^Mark up/ })).toHaveCount(0);
  await expect(view.getByRole("button", { name: "Next file" })).toHaveAttribute(
    "aria-disabled",
    "true",
  );
  await picture(page, info, "look-375-5-text");

  // At the last file a swipe on has nowhere to go.
  await swipe(page, view, "next");
  view = await showing(page, "notes.txt", "3 of 3");

  await swipe(page, view, "previous");
  view = await showing(page, "twelve-pages.pdf", "2 of 3");
  await swipe(page, view, "previous");
  view = await showing(page, "tall-picture.png", "1 of 3");

  // Zoomed in by a double tap, a swipe pans the picture; only from its edge
  // does it turn.
  const stage = view.getByTestId("image-stage");
  await page.waitForTimeout(350);
  await view.getByRole("img", { name: "tall-picture.png" }).dblclick();
  await expect(stage).toHaveAttribute("data-zoom", "250");
  // A double tap is the zoom's: it shows no controls.
  await page.waitForTimeout(400);
  await expect(view).toHaveAttribute("data-controls", "hidden");
  const room = await stage.evaluate((el) => el.scrollWidth - el.clientWidth);
  expect(room, "the zoomed picture is wider than its view").toBeGreaterThan(60);
  await picture(page, info, "look-375-6-zoomed");
  const lefts: number[] = [];
  for (let i = 0; i < 8; i += 1) {
    const before = await stage.evaluate((el) => el.scrollLeft);
    if (before >= room - 1) break;
    await swipe(page, view, "next");
    view = await showing(page, "tall-picture.png", "1 of 3");
    lefts.push(await stage.evaluate((el) => el.scrollLeft));
  }
  expect(lefts.length, "it panned before turning").toBeGreaterThan(0);
  expect(lefts.at(-1) ?? 0).toBeGreaterThanOrEqual(room - 1);
  await picture(page, info, "look-375-7-panned-to-edge");
  await swipe(page, view, "next");
  view = await showing(page, "twelve-pages.pdf", "2 of 3");
  await swipe(page, view, "previous");
  view = await showing(page, "tall-picture.png", "1 of 3");

  // Fitted again by a double tap, a swipe back from the first file is the
  // card, scrolled where it was.
  if ((await stage.getAttribute("data-zoom")) !== "100") {
    await page.waitForTimeout(350);
    await view.getByRole("img", { name: "tall-picture.png" }).dblclick();
  }
  await expect(stage).toHaveAttribute("data-zoom", "100");
  await swipe(page, view, "previous");
  await backAtTheCard(page, scrolled);
  await picture(page, info, "look-375-8-back-to-card");

  // The back swipe in from the left edge returns to the card from any file,
  // and Mark up is the card's markup on that file. The PDF's thumbnail is
  // scrolled into view first: a press on one out of view scrolls the card
  // itself, and the card is then back where that press left it.
  const pdf = page.getByRole("button", {
    name: /^Open linked file twelve-pages\.pdf/,
  });
  await pdf.evaluate((el) => el.scrollIntoView({ block: "center" }));
  const there = await atRest(page);
  await tap(page, pdf);
  view = await showing(page, "twelve-pages.pdf", "2 of 3");
  await reveal(page, view);
  await tap(
    page,
    view.getByRole("button", { name: "Mark up twelve-pages.pdf" }),
  );
  await showing(page, "twelve-pages.pdf", "2 of 3");
  const body = await view.getByTestId("card-file-body").boundingBox();
  if (!body) throw new Error("no file view");
  await drag(
    page,
    { x: 4, y: body.y + body.height / 2 },
    { x: 220, y: body.y + body.height / 2 },
  );
  await backAtTheCard(page, there);
  expect(await page.evaluate(() => window.__cardFiles)).toEqual([
    "open tall-picture.png",
    "open twelve-pages.pdf",
    "open notes.txt",
    "open twelve-pages.pdf",
    "open tall-picture.png",
    "open twelve-pages.pdf",
    "open tall-picture.png",
    "open twelve-pages.pdf",
    "mark up twelve-pages.pdf",
  ]);
});

/** The count Find shows, once its search has answered. */
async function found(view: Locator, label: string | RegExp): Promise<void> {
  await expect(view.getByTestId("find-count")).toHaveText(label, {
    timeout: 15_000,
  });
}

/** Opens Find on the file and searches for `query`. */
async function find(
  page: Page,
  view: Locator,
  query: string,
): Promise<Locator> {
  await reveal(page, view);
  await tap(page, view.getByRole("button", { name: "Find in this file" }));
  const box = view.getByRole("searchbox", { name: "Find in this file" });
  await expect(box).toBeFocused();
  await box.fill(query);
  return box;
}

/**
 * Where the current Find mark starts and ends across PDF page `n`, in the
 * page's own points from its left edge, as drawn on screen.
 */
async function currentMarkInPoints(
  page: Page,
  n: number,
): Promise<{ left: number; right: number }> {
  return page.evaluate((n) => {
    const reg = (CSS as unknown as { highlights: Map<string, Iterable<Range>> })
      .highlights;
    const [range] = [...(reg.get("hylla-find-current") ?? [])];
    const canvas = document.querySelector(`[data-pdf-page="${n}"] canvas`);
    if (range === undefined || canvas === null) {
      throw new Error("no current mark, or no page drawn");
    }
    const r = range.getBoundingClientRect();
    const c = canvas.getBoundingClientRect();
    // A US Letter page, 612 pt across (the fixture's MediaBox).
    const k = 612 / c.width;
    return { left: (r.left - c.left) * k, right: (r.right - c.left) * k };
  }, n);
}

/** How many hits the page marks, and how many as the current one. */
async function marked(page: Page): Promise<[number, number]> {
  return page.evaluate(() => {
    const reg = (
      CSS as unknown as { highlights: Map<string, { size: number }> }
    ).highlights;
    return [
      reg.get("hylla-find")?.size ?? 0,
      reg.get("hylla-find-current")?.size ?? 0,
    ];
  });
}

test("DL-677: a picture, a PDF, a Markdown file and a code file each fill the screen, show controls on a tap, pinch, find with N of M, and swipe on, at 393 x 852", async ({
  page,
}, info) => {
  chromiumPhoneOnly(info);
  await page.setViewportSize({ width: 393, height: 852 });
  await mount(page, true, 0, "four");
  await tap(
    page,
    page.getByRole("button", { name: "Open linked file tall-picture.png" }),
  );

  // The picture.
  let view = await showing(page, "tall-picture.png", "1 of 4");
  const stage = view.getByTestId("image-stage");
  await expect(
    view.getByRole("img", { name: "tall-picture.png" }),
  ).toBeVisible();
  await wholeScreen(page, view);
  await picture(page, info, "dl677-1-picture-1-hidden");
  await reveal(page, view);
  await picture(page, info, "dl677-1-picture-2-controls");
  await tapFile(page, view);
  await expect(view).toHaveAttribute("data-controls", "hidden");
  const sbox = await stage.boundingBox();
  if (!sbox) throw new Error("no stage");
  await pinch(page, {
    x: sbox.x + sbox.width / 2,
    y: sbox.y + sbox.height / 2,
  });
  await expect
    .poll(async () => Number(await stage.getAttribute("data-zoom")))
    .toBeGreaterThan(150);
  // The page itself never zoomed: only the picture did.
  expect(await page.evaluate(() => window.visualViewport?.scale ?? 1)).toBe(1);
  await picture(page, info, "dl677-1-picture-3-pinched");
  // A picture has no words: no Find is offered.
  await reveal(page, view);
  await expect(
    view.getByRole("button", { name: "Find in this file" }),
  ).toHaveCount(0);
  // Back to fit, so the swipe turns rather than pans.
  await page.waitForTimeout(350);
  await view.getByRole("img", { name: "tall-picture.png" }).dblclick();
  if ((await stage.getAttribute("data-zoom")) !== "100") {
    await page.waitForTimeout(350);
    await view.getByRole("img", { name: "tall-picture.png" }).dblclick();
  }
  await expect(stage).toHaveAttribute("data-zoom", "100");
  await swipe(page, view, "next");

  // The PDF, in Hylla's own PDF view.
  view = await showing(page, "twelve-pages.pdf", "2 of 4");
  await expect(
    view.locator('[data-pdf-page="1"][data-drawn="drawn"]'),
  ).toHaveCount(1, { timeout: 30_000 });
  await wholeScreen(page, view);
  await picture(page, info, "dl677-2-pdf-1-hidden");
  await reveal(page, view);
  await picture(page, info, "dl677-2-pdf-2-controls");
  await tapFile(page, view);
  await expect(view).toHaveAttribute("data-controls", "hidden");
  const pdf = view.getByTestId("attachment-pdf");
  const pbox = await view.getByTestId("editor-pdf").boundingBox();
  if (!pbox) throw new Error("no pdf");
  await pinch(page, {
    x: pbox.x + pbox.width / 2,
    y: pbox.y + pbox.height / 3,
  });
  await expect
    .poll(async () => Number(await pdf.getAttribute("data-zoom")))
    .toBeGreaterThan(150);
  await picture(page, info, "dl677-2-pdf-3-pinched");
  await page.waitForTimeout(350);
  await pdf.dblclick();
  await expect(pdf).toHaveAttribute("data-zoom", "100");
  // A General weight other than normal, as the phone's is: the page's words
  // must not take it, or every letter after the first moves.
  await page.evaluate(() =>
    document.documentElement.style.setProperty("--weight-normal", "300"),
  );
  const pdfBox = await find(page, view, "fixture page");
  await found(view, "1 of 12");
  // The mark is on the words where the page draws them, not letters off.
  // Page 1's title is one run, "Hylla PDF fixture page 1 of 12", Helvetica
  // 30 pt from x = 72 pt; its letters' widths are Helvetica's own (AFM), so
  // "fixture page" runs from 215.34 pt to 372.09 pt. Within a fifth of its
  // narrowest letter, "i" (6.66 pt).
  const mark = await currentMarkInPoints(page, 1);
  expect(Math.abs(mark.left - 215.34), `left ${mark.left}`).toBeLessThan(1.3);
  expect(Math.abs(mark.right - 372.09), `right ${mark.right}`).toBeLessThan(
    1.3,
  );
  await page.evaluate(() =>
    document.documentElement.style.removeProperty("--weight-normal"),
  );
  await tap(page, view.getByRole("button", { name: "Next match" }));
  await found(view, "2 of 12");
  await expect.poll(() => marked(page)).toEqual([expect.any(Number), 1]);
  await picture(page, info, "dl677-2-pdf-4-find");
  await tap(page, view.getByRole("button", { name: "Close find" }));
  await expect(pdfBox).toHaveCount(0);
  await expect.poll(() => marked(page)).toEqual([0, 0]);
  await swipe(page, view, "next");

  // The Markdown file, rendered by the app's own Markdown view.
  view = await showing(page, "plan.md", "3 of 4");
  await expect(
    view.getByRole("heading", { name: "The viewer plan" }),
  ).toBeVisible();
  await wholeScreen(page, view);
  await picture(page, info, "dl677-3-markdown-1-hidden");
  await reveal(page, view);
  // Its Raw and Rendered switch is with the controls, a finger's size.
  await expect(view.getByRole("button", { name: "Raw" })).toBeVisible();
  await picture(page, info, "dl677-3-markdown-2-controls");
  await tapFile(page, view);
  await expect(view).toHaveAttribute("data-controls", "hidden");
  const words = view.getByTestId("markdown-words");
  const wbox = await words.boundingBox();
  if (!wbox) throw new Error("no words");
  const paragraph = words.locator("p").first();
  const textSize = () =>
    paragraph.evaluate((el) =>
      Number.parseFloat(getComputedStyle(el).fontSize),
    );
  const before = await textSize();
  await pinch(page, { x: wbox.x + wbox.width / 2, y: wbox.y + 200 });
  await expect
    .poll(async () => Number(await words.getAttribute("data-zoom")))
    .toBeGreaterThan(150);
  // The words themselves are larger, and still wrap inside the screen.
  expect(await textSize()).toBeGreaterThan(before * 1.4);
  expect(
    await words.evaluate((el) => el.scrollWidth <= el.clientWidth + 1),
  ).toBe(true);
  await picture(page, info, "dl677-3-markdown-3-pinched");
  await find(page, view, "viewer");
  await found(view, "1 of 3");
  await tap(page, view.getByRole("button", { name: "Next match" }));
  await found(view, "2 of 3");
  await expect.poll(() => marked(page)).toEqual([3, 1]);
  await picture(page, info, "dl677-3-markdown-4-find");
  await tap(page, view.getByRole("button", { name: "Close find" }));
  await swipe(page, view, "next");

  // The code file, in the app's own editor.
  view = await showing(page, "viewer.ts", "4 of 4");
  await expect(view.locator(".cm-content")).toContainText("export function");
  await wholeScreen(page, view);
  await picture(page, info, "dl677-4-code-1-hidden");
  await reveal(page, view);
  await picture(page, info, "dl677-4-code-2-controls");
  await tapFile(page, view);
  await expect(view).toHaveAttribute("data-controls", "hidden");
  // Opened to be read: the taps on its words were the viewer's. What they
  // reached is no field, so no caret and no keyboard (seen on the simulator).
  const code = view.locator(".cm-content");
  await expect(code).toHaveAttribute("contenteditable", "false");
  expect(
    await page.evaluate(
      () => (document.activeElement as HTMLElement | null)?.isContentEditable,
    ),
  ).not.toBe(true);
  const editor = view.locator("[data-text-zoom]");
  const ebox = await editor.boundingBox();
  if (!ebox) throw new Error("no editor");
  // WebKit starts touch rules afresh at a region that scrolls: the pinch
  // must be the code's inside the editor's scroller too, not only around it.
  expect(
    await view
      .locator(".cm-scroller")
      .evaluate((el) => getComputedStyle(el).touchAction),
  ).toBe("pan-x pan-y");
  const sizeBefore = await view
    .locator(".cm-scroller")
    .evaluate((el) => Number.parseFloat(getComputedStyle(el).fontSize));
  await pinch(page, { x: ebox.x + ebox.width / 2, y: ebox.y + 200 });
  await expect
    .poll(async () => Number(await editor.getAttribute("data-text-zoom")))
    .toBeGreaterThan(150);
  expect(
    await view
      .locator(".cm-scroller")
      .evaluate((el) => Number.parseFloat(getComputedStyle(el).fontSize)),
  ).toBeGreaterThan(sizeBefore * 1.4);
  // Wider than the screen, the code scrolls under its line numbers: they
  // are drawn on the page's background, never see-through over the code.
  expect(
    await view
      .locator(".cm-gutters")
      .evaluate((el) => getComputedStyle(el).backgroundColor),
  ).toBe(
    await page.evaluate(() => getComputedStyle(document.body).backgroundColor),
  );
  // The pinch scales the size the settings give: a new size shows at once,
  // still pinched, with no floor of the viewer's own.
  const zoom = Number(await editor.getAttribute("data-text-zoom")) / 100;
  const scrollerSize = () =>
    view
      .locator(".cm-scroller")
      .evaluate((el) => Number.parseFloat(getComputedStyle(el).fontSize));
  for (const setting of [10, 20]) {
    await page.evaluate(
      (px) =>
        document.documentElement.style.setProperty(
          "--editor-font-size",
          `${px}px`,
        ),
      setting,
    );
    await expect.poll(scrollerSize).toBeCloseTo(setting * zoom, 0);
  }
  await page.evaluate(() =>
    document.documentElement.style.removeProperty("--editor-font-size"),
  );
  await picture(page, info, "dl677-4-code-3-pinched");
  await find(page, view, "viewer");
  await found(view, "1 of 3");
  await tap(page, view.getByRole("button", { name: "Next match" }));
  await found(view, "2 of 3");
  // Previous steps back, and from the first wraps to the last.
  await tap(page, view.getByRole("button", { name: "Previous match" }));
  await found(view, "1 of 3");
  await tap(page, view.getByRole("button", { name: "Previous match" }));
  await found(view, "3 of 3");
  // The current hit is the editor's selection, and the keyboard stayed down.
  expect(
    await view
      .locator(".cm-content")
      .evaluate((el) => document.activeElement === el),
  ).toBe(false);
  await expect(view.getByTestId("find-meaning")).toHaveText(
    "Meaning search is not offered: Hylla cannot yet tell if this file has embeddings.",
  );
  await picture(page, info, "dl677-4-code-4-find");
  // Judged with Find open and a hit marked: the controls, the find bar and
  // its count. The code's own colours are the editor theme's, judged apart:
  // the light theme's comments and strings fall short of 4.5:1 today, a
  // defect of the theme reported on its own card, not of this view.
  expect(
    (await scan(page, '[data-testid="card-file-controls"]')).map(
      (v) =>
        `${v.id}: ${v.help} at ${v.nodes.map((n) => `${n.target.join(" ")} (${n.any[0]?.message ?? ""})`).join(", ")}`,
    ),
  ).toEqual([]);
  await tap(page, view.getByRole("button", { name: "Close find" }));
  // Edit, from the controls, makes the code a field with the caret in it;
  // Done makes it a page to read again.
  await reveal(page, view);
  await tap(page, view.getByRole("button", { name: "Edit viewer.ts" }));
  await expect(code).toHaveAttribute("contenteditable", "true");
  await expect(code).toBeFocused();
  await picture(page, info, "dl677-4-code-5-editing");
  await tap(page, view.getByRole("button", { name: "Done editing viewer.ts" }));
  await expect(code).toHaveAttribute("contenteditable", "false");
  await expect(code).not.toBeFocused();
  // The last file: a swipe on has nowhere to go.
  await swipe(page, view, "next");
  await showing(page, "viewer.ts", "4 of 4");
  // Still zoomed, a swipe in from the left edge is back, to the card.
  expect(Number(await editor.getAttribute("data-text-zoom"))).toBeGreaterThan(
    150,
  );
  const edge = await view.getByTestId("card-file-body").boundingBox();
  if (!edge) throw new Error("no file view");
  const y = edge.y + edge.height / 2;
  // On the device the editor redraws the line under the finger as the swipe
  // begins, so the node the touch landed on leaves the page and the rest of
  // the touch never reaches the page's own listener. Done here as the editor
  // does it: the node under the finger is replaced by a copy once it is down.
  let replaced = "";
  await drag(page, { x: 4, y }, { x: 200, y }, async () => {
    replaced = await page.evaluate(
      ({ x, y }) => {
        const under = document.elementFromPoint(x, y);
        if (under === null || under === document.body) return "";
        under.replaceWith(under.cloneNode(true));
        return under.className || under.tagName;
      },
      { x: 4, y },
    );
  });
  expect(replaced, "a node under the finger was replaced").not.toBe("");
  await expect(card(page)).toBeVisible();
});

/**
 * Where the current Find hit is drawn and where the bar over the bottom of
 * the file begins, in the page's px: the code's boxed hit, or the marked
 * range in rendered words and a PDF's words.
 */
async function hitAgainstBar(
  view: Locator,
): Promise<{ top: number; bottom: number; bar: number; screen: number }> {
  return view.evaluate((el) => {
    const boxed = el.querySelector(".cm-hylla-find-current");
    let hit: DOMRect | undefined = boxed?.getBoundingClientRect();
    if (hit === undefined) {
      const reg = (
        CSS as unknown as { highlights: Map<string, Iterable<Range>> }
      ).highlights;
      const [range] = [...(reg.get("hylla-find-current") ?? [])];
      hit = range?.getBoundingClientRect();
    }
    const bar = el.querySelector('[data-testid="card-file-bottom"]');
    if (hit === undefined || bar === null) throw new Error("no hit or bar");
    return {
      top: hit.top,
      bottom: hit.bottom,
      bar: bar.getBoundingClientRect().top,
      screen: window.innerHeight,
    };
  });
}

/** The current hit is drawn in full above Find's bar, and on screen. */
async function hitAboveBar(view: Locator, what: string): Promise<void> {
  await expect
    .poll(
      async () => {
        const at = await hitAgainstBar(view);
        return at.top >= 0 && at.bottom <= at.bar && at.bar < at.screen;
      },
      {
        message: `${what}: the current hit above the Find bar`,
        timeout: 10_000,
      },
    )
    .toBe(true);
}

test("Find keeps a hit on a file's last line above its bar: code, rendered Markdown and a PDF, at 393 x 852", async ({
  page,
}, info) => {
  chromiumPhoneOnly(info);
  await page.setViewportSize({ width: 393, height: 852 });
  await mount(page, true, 0, "long");
  await scrollToLongFiles(page);
  await tap(
    page,
    page.getByRole("button", { name: /^Open linked file long\.ts/ }),
  );

  // The code: the one hit is the last line of a file far longer than the
  // screen, so the editor is scrolled to its very end.
  let view = file(page, "long.ts");
  await expect(view.locator(".cm-content")).toContainText("const line1 ");
  await find(page, view, "zebra");
  await found(view, "1 of 1");
  await hitAboveBar(view, "code");
  await picture(page, info, "find-room-1-code");
  await tap(page, view.getByRole("button", { name: "Close find" }));
  // Edit keeps the place being read: the caret starts on a line in view,
  // and the code does not jump back to where the caret was before.
  const scroller = view.locator(".cm-scroller");
  // The number of the first line whose top is in view under the controls.
  // Edit draws the code at the size of a field, so the line the person reads
  // must stay there; a part line may round either way, so one is allowed.
  const controls = view.getByTestId("card-file-controls");
  const reading = () =>
    scroller.evaluate((el) => {
      const bar = el
        .closest("section")
        ?.querySelector('[data-testid="card-file-controls"]');
      const top = Math.max(
        el.getBoundingClientRect().top,
        bar?.getBoundingClientRect().bottom ?? 0,
      );
      const line = [...el.querySelectorAll(".cm-line")].find(
        (l) => l.getBoundingClientRect().top >= top - 1,
      );
      return Number(/line(\d+)/.exec(line?.textContent ?? "")?.[1] ?? -1);
    });
  await reveal(page, view);
  const readAt = await reading();
  expect(readAt, "read far down the file").toBeGreaterThan(60);
  await tap(page, view.getByRole("button", { name: "Edit long.ts" }));
  await expect(view.locator(".cm-content")).toBeFocused();
  await page.waitForTimeout(300);
  expect(
    Math.abs((await reading()) - readAt),
    `the code stayed at line ${readAt}`,
  ).toBeLessThanOrEqual(1);
  const caretLine = view.locator(".cm-activeLine");
  const [lineBox, scrollBox, barBox] = await Promise.all([
    caretLine.boundingBox(),
    scroller.boundingBox(),
    controls.boundingBox(),
  ]);
  if (!lineBox || !scrollBox || !barBox) {
    throw new Error("no caret line, scroller or controls");
  }
  // Under the controls, never behind them; within part of a pixel, as the
  // line is drawn on a fractional row.
  expect(lineBox.y, "the caret on a line in view").toBeGreaterThanOrEqual(
    barBox.y + barBox.height - 2,
  );
  expect(lineBox.y + lineBox.height).toBeLessThanOrEqual(
    scrollBox.y + scrollBox.height,
  );
  await picture(page, info, "find-room-1b-code-editing");
  await tap(page, view.getByRole("button", { name: "Done editing long.ts" }));
  // Done keeps it too, though the code goes back to its reading size.
  await page.waitForTimeout(300);
  expect(
    Math.abs((await reading()) - readAt),
    `still at line ${readAt} after Done`,
  ).toBeLessThanOrEqual(1);
  await reveal(page, view);
  await tap(page, view.getByRole("button", { name: "Next file" }));

  // Rendered Markdown, its last paragraph.
  view = file(page, "long.md");
  await expect(
    view.getByRole("heading", { name: "A long plan" }),
  ).toBeVisible();
  await find(page, view, "zebra");
  await found(view, "1 of 1");
  await hitAboveBar(view, "rendered Markdown");
  await picture(page, info, "find-room-2-markdown");
  await tap(page, view.getByRole("button", { name: "Close find" }));
  await reveal(page, view);
  await tap(page, view.getByRole("button", { name: "Next file" }));

  // The PDF: the last line of its last page.
  view = file(page, "twelve-pages.pdf");
  await expect(
    view.locator('[data-pdf-page="1"][data-drawn="drawn"]'),
  ).toHaveCount(1, { timeout: 30_000 });
  await find(page, view, "page 12, line 23");
  await found(view, "1 of 1");
  await expect(
    view.locator('[data-pdf-page="12"][data-drawn="drawn"]'),
  ).toHaveCount(1, { timeout: 30_000 });
  await hitAboveBar(view, "PDF");
  await picture(page, info, "find-room-3-pdf");
});

/** Scrolls the long card with a finger until its code file is in view. */
async function scrollToLongFiles(page: Page): Promise<void> {
  const thumb = page.getByRole("button", {
    name: /^Open linked file long\.ts/,
  });
  const box = await cardBody(page).boundingBox();
  if (!box) throw new Error("no card");
  for (let i = 0; i < 8 && !(await inView(thumb, cardBody(page))); i += 1) {
    await drag(
      page,
      { x: box.x + box.width / 2, y: box.y + box.height * 0.8 },
      { x: box.x + box.width / 2, y: box.y + box.height * 0.3 },
    );
    await page.waitForTimeout(300);
  }
  expect(await inView(thumb, cardBody(page)), "the code file in view").toBe(
    true,
  );
}

test("an editor not opened from a card draws its code at exactly the size set, and follows a new one", async ({
  page,
  browserName,
}, info) => {
  test.skip(
    browserName !== "webkit" || !info.project.name.endsWith("1280x800"),
    "the desktop's editor, judged at the desktop's size in its own engine",
  );
  // The desktop's own editor stack and styles, with none of the phone's.
  await installTauriStub(page);
  await page.goto("/kanban.html", { waitUntil: "load" });
  await page.addScriptTag({
    type: "module",
    content:
      'import { mountPlainEditor } from "/tests/e2e/mount/plainEditor.tsx"; mountPlainEditor();',
  });
  const pane = page.locator('[data-editor-path="/project/plain.ts"]');
  await expect(pane.locator(".cm-content")).toContainText("export function");
  await expect(pane.getByTestId("card-file-pager")).toHaveCount(0);
  const size = () =>
    pane
      .locator(".cm-scroller")
      .evaluate((el) => Number.parseFloat(getComputedStyle(el).fontSize));
  // The setting as the app writes it on the root (`applyFonts`).
  for (const setting of [12, 18, 12]) {
    await page.evaluate(
      (px) =>
        document.documentElement.style.setProperty(
          "--editor-font-size",
          `${px}px`,
        ),
      setting,
    );
    await expect.poll(size).toBe(setting);
  }
  // Typed in as ever, with no Edit to press first.
  await expect(pane.locator(".cm-content")).toHaveAttribute(
    "contenteditable",
    "true",
  );
  await expect(page.getByRole("button", { name: /^Edit / })).toHaveCount(0);
  await picture(page, info, "desktop-plain-editor");
});

test("while a turn waits on the desktop, each swipe turns exactly one file, from the edge of a zoomed picture too", async ({
  page,
}, info) => {
  chromiumPhoneOnly(info);
  // Each turn waits on the desktop's word that the file is trusted, over
  // the phone's link, as on the simulator.
  await mount(page, false, 1500);
  await tap(
    page,
    page.getByRole("button", { name: "Open linked file tall-picture.png" }),
  );
  let view = await showing(page, "tall-picture.png", "1 of 3");

  // Two quick swipes as it opens: two files on, never the same one twice.
  await swipe(page, view, "next");
  await swipe(page, view, "next");
  view = await showing(page, "notes.txt", "3 of 3");
  await reveal(page, view);
  await tap(page, view.getByRole("button", { name: "Previous file" }));
  view = await showing(page, "twelve-pages.pdf", "2 of 3");
  // Turned to by Previous, its own Previous holds focus; a finger's turn
  // leaves the controls to the next tap, as the file before had them.
  await expect(
    view.getByRole("button", { name: "Previous file" }),
  ).toBeFocused();
  await reveal(page, view);
  await tap(page, view.getByRole("button", { name: "Previous file" }));
  view = await showing(page, "tall-picture.png", "1 of 3");

  // Zoomed: swipes pan to the edge, then one swipe turns one file, and says
  // so at once, while the desktop answers.
  const stage = view.getByTestId("image-stage");
  await page.waitForTimeout(350);
  await view.getByRole("img", { name: "tall-picture.png" }).dblclick();
  await expect(stage).toHaveAttribute("data-zoom", "250");
  const room = await stage.evaluate((el) => el.scrollWidth - el.clientWidth);
  for (let i = 0; i < 8; i += 1) {
    if ((await stage.evaluate((el) => el.scrollLeft)) >= room - 1) break;
    await swipe(page, view, "next");
    await page.waitForTimeout(300);
  }
  await expect(view.getByTestId("card-file-position")).toHaveText(
    "tall-picture.png, 1 of 3",
  );
  await swipe(page, view, "next");
  await expect(view.getByTestId("card-file-position")).toHaveText(
    "twelve-pages.pdf, 2 of 3",
    { timeout: 500 },
  );
  // Seen, not only heard: the bar names the file turned to, with a sign it
  // is opening.
  await expect(view.getByRole("heading", { level: 2 })).toHaveText(
    "twelve-pages.pdf",
    { timeout: 500 },
  );
  await expect(view.getByTestId("card-file-opening")).toBeAttached();
  await reveal(page, view);
  await look(page, info, "look-375x667-portrait-turning");
  view = await showing(page, "twelve-pages.pdf", "2 of 3");
  await page.waitForTimeout(2000);
  await showing(page, "twelve-pages.pdf", "2 of 3");
  await swipe(page, view, "next");
  await showing(page, "notes.txt", "3 of 3");
});

/** A layout shot: to the evidence folder by its own name when one is declared. */
async function look(page: Page, info: TestInfo, name: string): Promise<void> {
  const dir = process.env.HYLLA_E2E_EVIDENCE_DIR;
  await page.evaluate(() => document.fonts.ready);
  await page.screenshot({
    path:
      dir === undefined ? info.outputPath(`${name}.png`) : `${dir}/${name}.png`,
  });
}

for (const [w, h, notch] of [
  [375, 667, false],
  [393, 852, true],
] as const) {
  test(`edge to edge either way up, the controls floating over the file, at ${w} x ${h} and on its side`, async ({
    page,
  }, info) => {
    chromiumPhoneOnly(info);
    for (const [name, vw, vh, scheme] of [
      ["portrait", w, h, "light"],
      ["landscape", h, w, "light"],
      ["portrait", w, h, "dark"],
      ["landscape", h, w, "dark"],
    ] as const) {
      const shot = (kind: string) =>
        look(
          page,
          info,
          `look-${w}x${h}-${name}-${kind}${scheme === "dark" ? "-dark" : ""}`,
        );
      // The theme is read as the page loads.
      await page.emulateMedia({ colorScheme: scheme });
      await page.setViewportSize({ width: vw, height: vh });
      await mount(page, notch && name === "portrait");
      // At the card the app's tab bar stands, either way up.
      const tabBar = page.getByTestId("phone-tab-bar");
      await expect(tabBar).toBeVisible();
      await tap(
        page,
        page.getByRole("button", { name: "Open linked file tall-picture.png" }),
      );
      let view = await showing(page, "tall-picture.png", "1 of 3");
      await expect(
        view.getByRole("img", { name: "tall-picture.png" }),
      ).toBeVisible();
      await wholeScreen(page, view);
      await shot("picture");
      await reveal(page, view);
      const body = await view.getByTestId("card-file-body").boundingBox();
      const nav = await view
        .getByRole("navigation", { name: "Card files" })
        .boundingBox();
      const back = await view
        .getByRole("button", { name: "Back" })
        .boundingBox();
      if (!body || !nav || !back) throw new Error("not laid out");
      // The controls float over the file, which keeps the whole screen.
      expect(body).toEqual({ x: 0, y: 0, width: vw, height: vh });
      expect(back.y, "at the top").toBeLessThan(vh / 3);
      expect(nav.y, "at the bottom").toBeGreaterThan(vh / 2);
      // Every control on screen, a finger's size.
      for (const control of ["Back", "Previous file", "Next file"]) {
        const box = await view
          .getByRole("button", { name: control })
          .boundingBox();
        expect(box, control).not.toBeNull();
        if (box) {
          expect(box.x + box.width, control).toBeLessThanOrEqual(vw);
          expect(box.y + box.height, control).toBeLessThanOrEqual(vh);
          expect(box.height, control).toBeGreaterThanOrEqual(44);
        }
      }
      await shot("picture-controls");
      await swipe(page, view, "next");
      view = await showing(page, "twelve-pages.pdf", "2 of 3");
      await expect(view.locator('[aria-label^="Page 1 of 12"]')).toBeVisible({
        timeout: 30_000,
      });
      await wholeScreen(page, view);
      await shot("pdf");
      await swipe(page, view, "next");
      view = await showing(page, "notes.txt", "3 of 3");
      await expect(view.locator(".cm-content")).toContainText(
        "Things to check",
      );
      await shot("text");
      // Back is one tap, and the card has its tab bar again.
      await reveal(page, view);
      await tap(page, view.getByRole("button", { name: "Back" }));
      await expect(card(page)).toBeVisible();
      await expect(tabBar).toBeVisible();
    }
  });
}

test("the files are reached and left by keyboard, and nothing moves for reduced motion", async ({
  page,
  browserName,
}, info) => {
  // No finger here, so no CDP: the engine the phone ships judges it.
  test.skip(
    browserName !== "webkit" || !info.project.name.endsWith("375x667"),
    "keyboard alone, judged once, at the phone's size in its own engine",
  );
  await page.emulateMedia({ reducedMotion: "reduce" });
  await mount(page, false);
  await page
    .getByRole("button", { name: "Open linked file tall-picture.png" })
    .focus();
  await page.keyboard.press("Enter");
  let view = await showing(page, "tall-picture.png", "1 of 3");

  // Every control is a stop for the keyboard, hidden or not, and focus on
  // one shows it.
  await view.getByRole("button", { name: "Back" }).focus();
  await expect(view.getByTestId("card-file-controls")).toHaveCSS(
    "opacity",
    "1",
  );
  const names: string[] = [];
  for (let i = 0; i < 14; i += 1) {
    const name = await page.evaluate(
      () =>
        document.activeElement?.getAttribute("aria-label") ??
        document.activeElement?.textContent?.trim() ??
        "",
    );
    if (names.includes(name)) break;
    names.push(name);
    await page.keyboard.press("Tab");
  }
  expect(names).toEqual(
    expect.arrayContaining([
      "Back",
      "Mark up tall-picture.png",
      "Previous file",
      "Next file",
    ]),
  );

  // Next by keyboard: the file turned to takes focus on its own Next.
  await view.getByRole("button", { name: "Next file" }).focus();
  await page.keyboard.press("Enter");
  view = await showing(page, "twelve-pages.pdf", "2 of 3");
  await expect(view.getByRole("button", { name: "Next file" })).toBeFocused();
  // The turn slides nothing: no keyframe animation runs in the file's view
  // (a button's colour easing on focus is the app's own, everywhere).
  expect(
    await view.evaluate((el) =>
      el
        .getAnimations({ subtree: true })
        .filter((a) => a instanceof CSSAnimation)
        .map((a) => (a as CSSAnimation).animationName),
    ),
  ).toEqual([]);

  // Find by keyboard: Enter steps on, Escape closes and gives focus back.
  await view.getByRole("button", { name: "Find in this file" }).focus();
  await page.keyboard.press("Enter");
  const box = view.getByRole("searchbox", { name: "Find in this file" });
  await expect(box).toBeFocused();
  await page.keyboard.type("fixture page");
  await found(view, "1 of 12");
  await page.keyboard.press("Enter");
  await found(view, "2 of 12");
  await page.keyboard.press("Escape");
  await expect(box).toHaveCount(0);
  await expect(
    view.getByRole("button", { name: "Find in this file" }),
  ).toBeFocused();

  // Back by keyboard: the card.
  await view.getByRole("button", { name: "Back" }).focus();
  await page.keyboard.press("Enter");
  await expect(card(page)).toBeVisible();
});

test("on a notched iPhone the controls keep clear of the camera and the home bar, at 390 x 844", async ({
  page,
}, info) => {
  chromiumPhoneOnly(info);
  await page.setViewportSize({ width: 390, height: 844 });
  await mount(page, true);
  const scrolled = await scrollToFiles(page);
  await picture(page, info, "look-390-1-card");
  await tap(
    page,
    page.getByRole("button", { name: "Open linked file tall-picture.png" }),
  );
  let view = await showing(page, "tall-picture.png", "1 of 3");
  await reveal(page, view);
  const back = await view.getByRole("button", { name: "Back" }).boundingBox();
  const next = await view
    .getByRole("button", { name: "Next file" })
    .boundingBox();
  if (!back || !next) throw new Error("controls not laid out");
  expect(back.y, "under the notch").toBeGreaterThanOrEqual(47);
  expect(next.y + next.height, "above the home bar").toBeLessThanOrEqual(
    844 - 34,
  );
  await picture(page, info, "look-390-2-picture");

  await swipe(page, view, "next");
  view = await showing(page, "twelve-pages.pdf", "2 of 3");
  await swipe(page, view, "next");
  view = await showing(page, "notes.txt", "3 of 3");
  await expect(view.locator(".cm-content")).toContainText(
    "Things to check on the phone",
  );
  // The code's first line sits below the camera, not under it.
  const line = await view.locator(".cm-line").first().boundingBox();
  expect(line?.y ?? 0, "first line under the notch").toBeGreaterThanOrEqual(47);
  await picture(page, info, "look-390-3-text");

  await reveal(page, view);
  await tap(page, view.getByRole("button", { name: "Back" }));
  await backAtTheCard(page, scrolled);
  await picture(page, info, "look-390-4-back-to-card");
});
