import {
  type CDPSession,
  expect,
  type Locator,
  type Page,
  type TestInfo,
  test,
} from "@playwright/test";
import { scan } from "./a11y-scan";
import { picture } from "./picture";
import { installTauriStub } from "./tauri-stub";

/**
 * A CARD'S FILES ON THE PHONE (DL-662, DL-664), driven with a finger in a real
 * browser at an iPhone's size, with and without its notch:
 *
 * - a tap on a picture opens it where every file opens, full screen;
 * - a sideways swipe, or Previous and Next, turns through every kind of file
 *   in the order the card lists them, saying "N of M";
 * - a zoomed picture pans first and turns the page only from its edge;
 * - a swipe back from the first file, the back arrow, or the back swipe from
 *   the left edge returns to the card where it was scrolled;
 * - "Mark up" is with the picture and the PDF, not the text.
 *
 * The touches are the browser's own (Chrome's input pipeline, so a drag pans
 * a view as a finger does), which only Chromium offers a page; the finger on
 * WebKit is seen on the simulator. The phone is the app's own file list,
 * editor stack, tab trail and card-file open (`mount/cardFiles.tsx`); what the
 * card hands the open on the phone build is held by
 * `KanbanCardDetail.phoneFiles.test.tsx`.
 */

test.use({ hasTouch: true });
test.describe.configure({ timeout: 120_000 });

function chromiumPhoneOnly(info: TestInfo): void {
  test.skip(
    info.project.name !== "mobile-375x667",
    "a finger needs Chromium's touch input; judged once, at the phone's sizes",
  );
}

async function mount(page: Page, notch: boolean, turnMs = 0): Promise<void> {
  await installTauriStub(page);
  await page.goto("/kanban.html", { waitUntil: "load" });
  await page.addScriptTag({
    type: "module",
    content: `import { mountCardFiles } from "/tests/e2e/mount/cardFiles.tsx"; mountCardFiles(${notch}, "three", ${turnMs});`,
  });
  await expect(page.getByTestId("phone-card")).toBeVisible({ timeout: 30_000 });
  await page.evaluate(() => document.fonts.ready);
}

type Point = { x: number; y: number };

/** One finger down at `from`, slid to `to`, and lifted: the browser's own touch. */
async function drag(page: Page, from: Point, to: Point): Promise<void> {
  const cdp: CDPSession = await page.context().newCDPSession(page);
  const at = (p: Point) => [{ x: p.x, y: p.y, id: 1 }];
  await cdp.send("Input.dispatchTouchEvent", {
    type: "touchStart",
    touchPoints: at(from),
  });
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
  // A flick coasts on after the finger lifts: read where it came to rest.
  let top = -1;
  for (let i = 0; i < 40; i += 1) {
    const now = await cardBody(page).evaluate((el) => el.scrollTop);
    if (now === top) break;
    top = now;
    await page.waitForTimeout(150);
  }
  expect(top, "the card scrolled").toBeGreaterThan(0);
  return top;
}

async function backAtTheCard(page: Page, scrolled: number): Promise<void> {
  await expect(card(page)).toBeVisible();
  expect(await cardBody(page).evaluate((el) => el.scrollTop)).toBe(scrolled);
}

test("a card's files open where every file opens and turn with a finger, at 375 x 667", async ({
  page,
}, info) => {
  chromiumPhoneOnly(info);
  await page.setViewportSize({ width: 375, height: 667 });
  await mount(page, false);
  const scrolled = await scrollToFiles(page);
  await picture(page, info, "look-375-1-card");

  // A tap on the picture opens it, filling the phone, on that picture.
  await tap(
    page,
    page.getByRole("button", { name: "Open linked file tall-picture.png" }),
  );
  let view = await showing(page, "tall-picture.png", "1 of 3");
  await expect(
    view.getByRole("img", { name: "tall-picture.png" }),
  ).toBeVisible();
  const box = await view.boundingBox();
  // Upright, the app's tab bar stays under the file, as under every screen.
  const tabBar = await page.getByTestId("phone-tab-bar").boundingBox();
  expect(tabBar, "the app's tab bar, upright").not.toBeNull();
  expect(box?.width ?? 0).toBeGreaterThanOrEqual(375 - 24 - 1);
  expect(box?.height ?? 0).toBeGreaterThanOrEqual(
    667 - 16 - (tabBar?.height ?? 0) - 1,
  );
  await expect(
    view.getByRole("button", { name: "Mark up tall-picture.png" }),
  ).toBeVisible();
  // Already the whole screen: the picture offers no Full screen of its own.
  await expect(view.getByRole("button", { name: "Zoom in" })).toBeVisible();
  await expect(view.getByRole("button", { name: "Full screen" })).toHaveCount(
    0,
  );
  await picture(page, info, "look-375-2-picture");
  expect(
    (await scan(page, '[data-testid="phone-file"]')).map(
      (v) => `${v.id}: ${v.help}`,
    ),
  ).toEqual([]);

  // A swipe turns to the next file in the card's order: the PDF.
  await swipe(page, view, "next");
  view = await showing(page, "twelve-pages.pdf", "2 of 3");
  await expect(view.getByTestId("editor-pdf")).toBeVisible();
  await expect(view.locator('[aria-label^="Page 1 of 12"]')).toBeVisible({
    timeout: 30_000,
  });
  await expect(
    view.getByRole("button", { name: "Mark up twelve-pages.pdf" }),
  ).toBeVisible();
  await picture(page, info, "look-375-3-pdf");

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
  await picture(page, info, "look-375-4-text");

  // At the last file a swipe on has nowhere to go.
  await swipe(page, view, "next");
  view = await showing(page, "notes.txt", "3 of 3");

  await swipe(page, view, "previous");
  view = await showing(page, "twelve-pages.pdf", "2 of 3");
  await swipe(page, view, "previous");
  view = await showing(page, "tall-picture.png", "1 of 3");

  // Zoomed in, a swipe pans the picture; only from its edge does it turn.
  const stage = view.getByTestId("image-stage");
  const controls = view.getByRole("toolbar", { name: "Picture controls" });
  for (let i = 0; i < 5; i += 1) {
    await tap(page, controls.getByRole("button", { name: "Zoom in" }));
  }
  await expect(stage).toHaveAttribute("data-zoom", "305");
  const room = await stage.evaluate((el) => el.scrollWidth - el.clientWidth);
  expect(room, "the zoomed picture is wider than its view").toBeGreaterThan(60);
  await picture(page, info, "look-375-5-zoomed");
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
  await picture(page, info, "look-375-6-panned-to-edge");
  await swipe(page, view, "next");
  view = await showing(page, "twelve-pages.pdf", "2 of 3");
  await swipe(page, view, "previous");
  view = await showing(page, "tall-picture.png", "1 of 3");

  // Fitted again, a swipe back from the first file is the card, scrolled
  // where it was.
  if ((await stage.getAttribute("data-zoom")) !== "100") {
    await tap(page, controls.getByRole("button", { name: "Fit" }));
  }
  await expect(stage).toHaveAttribute("data-zoom", "100");
  await swipe(page, view, "previous");
  await backAtTheCard(page, scrolled);
  await picture(page, info, "look-375-7-back-to-card");

  // The back swipe in from the left edge returns to the card from any file,
  // and Mark up is the card's markup on that file.
  await tap(
    page,
    page.getByRole("button", { name: /^Open linked file twelve-pages\.pdf/ }),
  );
  view = await showing(page, "twelve-pages.pdf", "2 of 3");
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
  await backAtTheCard(page, scrolled);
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
  await tap(page, view.getByRole("button", { name: "Previous file" }));
  view = await showing(page, "twelve-pages.pdf", "2 of 3");
  await tap(page, view.getByRole("button", { name: "Previous file" }));
  view = await showing(page, "tall-picture.png", "1 of 3");

  // Zoomed: swipes pan to the edge, then one swipe turns one file, and says
  // so at once, while the desktop answers.
  const stage = view.getByTestId("image-stage");
  const controls = view.getByRole("toolbar", { name: "Picture controls" });
  for (let i = 0; i < 5; i += 1) {
    await tap(page, controls.getByRole("button", { name: "Zoom in" }));
  }
  await expect(stage).toHaveAttribute("data-zoom", "305");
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
  await expect(view.getByTestId("card-file-opening")).toBeVisible();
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
  test(`on its side at ${h} x ${w}, one bar over the file and the file most of the height; upright at ${w} x ${h}`, async ({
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
      const body = await view.getByTestId("card-file-body").boundingBox();
      const nav = await view
        .getByRole("navigation", { name: "Card files" })
        .boundingBox();
      const back = await view
        .getByRole("button", { name: "Back" })
        .boundingBox();
      if (!body || !nav || !back) throw new Error("not laid out");
      if (name === "landscape") {
        // The way through the files shares the name's bar, above the file,
        // and the app's tab bar steps aside: one bar, and the file the rest.
        expect(Math.abs(nav.y - back.y), "one bar").toBeLessThan(8);
        await expect(tabBar).toBeHidden();
        expect(
          await page.evaluate(() =>
            document.documentElement.style.getPropertyValue(
              "--phone-tab-bar-height",
            ),
          ),
          "nothing stands above a hidden bar",
        ).toBe("0px");
        expect(body.height / vh, "the file's share").toBeGreaterThan(0.8);
      } else {
        expect(nav.y, "under the file").toBeGreaterThan(
          body.y + body.height - 1,
        );
        await expect(tabBar).toBeVisible();
      }
      // Every control on screen.
      for (const control of ["Back", "Previous file", "Next file", "Zoom in"]) {
        const box = await view
          .getByRole("button", { name: control })
          .boundingBox();
        expect(box, control).not.toBeNull();
        if (box) {
          expect(box.x + box.width, control).toBeLessThanOrEqual(vw);
          expect(box.y + box.height, control).toBeLessThanOrEqual(vh);
        }
      }
      await shot("picture");
      await swipe(page, view, "next");
      view = await showing(page, "twelve-pages.pdf", "2 of 3");
      await expect(view.locator('[aria-label^="Page 1 of 12"]')).toBeVisible({
        timeout: 30_000,
      });
      await shot("pdf");
      await swipe(page, view, "next");
      view = await showing(page, "notes.txt", "3 of 3");
      await expect(view.locator(".cm-content")).toContainText(
        "Things to check",
      );
      await shot("text");
      // Back is one tap, and the card has its tab bar again.
      await tap(page, view.getByRole("button", { name: "Back" }));
      await expect(card(page)).toBeVisible();
      await expect(tabBar).toBeVisible();
    }
  });
}

test("the files are reached and left by keyboard, and nothing moves for reduced motion", async ({
  page,
}, info) => {
  chromiumPhoneOnly(info);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await mount(page, false);
  await page
    .getByRole("button", { name: "Open linked file tall-picture.png" })
    .focus();
  await page.keyboard.press("Enter");
  let view = await showing(page, "tall-picture.png", "1 of 3");

  // Every control is a stop for the keyboard.
  await view.getByRole("button", { name: "Back" }).focus();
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

  // Back by keyboard: the card.
  await view.getByRole("button", { name: "Back" }).focus();
  await page.keyboard.press("Enter");
  await expect(card(page)).toBeVisible();
});

test("on a notched iPhone the files keep clear of the camera and the home bar, at 390 x 844", async ({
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
  await picture(page, info, "look-390-3-text");

  await tap(page, view.getByRole("button", { name: "Back" }));
  await backAtTheCard(page, scrolled);
  await picture(page, info, "look-390-4-back-to-card");
});
