import type { CDPSession, Locator, Page, TestInfo } from "@playwright/test";
import { collectPageErrors } from "./console-collectors";
import { picture } from "./picture";
import { expect, test } from "./strict-page";
import { installTauriStub } from "./tauri-stub";

/**
 * A CARD'S FILES ON THE PHONE, USED CARELESSLY (DL-576, DL-662, DL-664): fast
 * swipes both ways, swipes while zoomed, a card with one file and a card with
 * ten of mixed kinds, Mark up then a swipe, and back from deep in a run of
 * turned files. Each ends with the view telling the truth: one file on show,
 * its "N of M" right, and back landing on the card where it was.
 *
 * Same phone as `phone-card-files.spec.ts` (`mount/cardFiles.tsx`); Apple's
 * markup itself is native and is seen on the simulator.
 */

test.use({ hasTouch: true });
test.describe.configure({ timeout: 180_000 });

function chromiumPhoneOnly(info: TestInfo): void {
  test.skip(
    info.project.name !== "mobile-375x667",
    "a finger needs Chromium's touch input; judged once, at the phone's sizes",
  );
}

/**
 * `turn`: how long each turn waits on the desktop before its file opens, or
 * `"held"` until the spec answers it (`window.__answerTurn`).
 */
async function mount(
  page: Page,
  set: "three" | "one" | "ten" | "four",
  turn: number | "held" = 0,
): Promise<void> {
  await installTauriStub(page);
  await page.goto("/kanban.html", { waitUntil: "load" });
  await page.addScriptTag({
    type: "module",
    content: `import { mountCardFiles } from "/tests/e2e/mount/cardFiles.tsx"; mountCardFiles(false, ${JSON.stringify(set)}, ${JSON.stringify(turn)});`,
  });
  await expect(page.getByTestId("phone-card")).toBeVisible({ timeout: 30_000 });
  await page.evaluate(() => document.fonts.ready);
}

type Point = { x: number; y: number };

async function drag(
  page: Page,
  from: Point,
  to: Point,
  steps = 12,
): Promise<void> {
  const cdp: CDPSession = await page.context().newCDPSession(page);
  const at = (p: Point) => [{ x: p.x, y: p.y, id: 1 }];
  await cdp.send("Input.dispatchTouchEvent", {
    type: "touchStart",
    touchPoints: at(from),
  });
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

async function tap(page: Page, target: Locator): Promise<void> {
  await page.waitForTimeout(350);
  await target.tap();
}

/** A single tap on the middle of the file: its controls show or hide. */
async function tapFile(page: Page, view: Locator): Promise<void> {
  const box = await view.getByTestId("card-file-body").boundingBox();
  if (!box) throw new Error("no file view");
  await page.waitForTimeout(350);
  await page.touchscreen.tap(box.x + box.width / 2, box.y + box.height / 2);
}

/**
 * The controls on show (DL-677 item 1: a tap shows them), by a tap on the
 * file when they are hidden, so a press then lands on them.
 */
async function reveal(page: Page, view: Locator): Promise<void> {
  if ((await view.getAttribute("data-controls")) !== "shown") {
    await tapFile(page, view);
  }
  await expect(view).toHaveAttribute("data-controls", "shown");
  await page.waitForTimeout(200);
}

const shown = (page: Page) =>
  page.locator(
    '[data-testid="phone-file"] [data-testid="card-file-pager"]:visible',
  );
const card = (page: Page) => page.getByTestId("phone-card");
const cardBody = (page: Page) => page.getByTestId("phone-card-body");

/**
 * Exactly one file on show and no turn waiting. A turn names the file it goes
 * to at once, on the file it leaves, so the place reads right before that
 * file is on show: whatever is read from the view then is the old file's.
 */
async function settled(page: Page): Promise<Locator> {
  await expect(shown(page)).toHaveCount(1);
  await expect(page.getByTestId("card-file-opening")).toHaveCount(0);
  return shown(page).first();
}

/** Exactly one file on show, no turn waiting, and it says `label`. */
async function showing(page: Page, label: string): Promise<Locator> {
  const view = await settled(page);
  await expect(view.getByTestId("card-file-position")).toHaveText(label);
  return view;
}

async function swipe(
  page: Page,
  view: Locator,
  way: "next" | "previous",
  steps = 12,
): Promise<void> {
  const box = await view.getByTestId("card-file-body").boundingBox();
  if (!box) throw new Error("no file view");
  const y = box.y + box.height / 2;
  const left = box.x + box.width * 0.2;
  const right = box.x + box.width * 0.8;
  if (way === "next") await drag(page, { x: right, y }, { x: left, y }, steps);
  else await drag(page, { x: left, y }, { x: right, y }, steps);
}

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

async function scrollCard(page: Page): Promise<number> {
  // Every thumbnail drawn first, so the card's height is final.
  await expect
    .poll(() =>
      cardBody(page).evaluate((el) =>
        [...el.querySelectorAll("img")].every((i) => i.complete),
      ),
    )
    .toBe(true);
  await page.waitForTimeout(500);
  // Scrolled so the first picture sits in view: a tap never scrolls it.
  await page
    .getByRole("button", { name: "Open linked file tall-picture.png" })
    .evaluate((el) => el.scrollIntoView({ block: "center" }));
  const top = await atRest(page);
  expect(top, "the card scrolled").toBeGreaterThan(0);
  return top;
}

test("fast swipes both ways leave one file on show, its place true, and back is the card", async ({
  page,
}, info) => {
  chromiumPhoneOnly(info);
  await mount(page, "three");
  const scrolled = await scrollCard(page);
  await tap(
    page,
    page.getByRole("button", { name: "Open linked file tall-picture.png" }),
  );
  let view = await showing(page, "tall-picture.png, 1 of 3");
  // A flurry, with no pause for the view to settle between swipes.
  const ways: ("next" | "previous")[] = [
    "next",
    "next",
    "previous",
    "next",
    "next",
    "next",
    "previous",
    "previous",
    "next",
    "previous",
  ];
  for (const way of ways) {
    const now = shown(page).first();
    await swipe(page, now, way, 3);
  }
  await page.waitForTimeout(800);
  view = await settled(page);
  const label = await view.getByTestId("card-file-position").textContent();
  expect(label, "a real place").toMatch(/^.+, [123] of 3$/);
  // Its heading names the file its place names.
  const name = (label ?? "").split(",")[0];
  await expect(view.getByRole("heading", { level: 2 })).toHaveText(name);
  // Each file opened once: three tabs at most, however often it was turned to.
  await expect(
    page.locator('[data-testid="phone-file"] [data-testid="card-file-pager"]'),
  ).toHaveCount(3);
  await picture(page, info, "look-entropy-1-after-flurry");
  await reveal(page, view);
  await tap(page, view.getByRole("button", { name: "Back" }));
  await expect(card(page)).toBeVisible();
  expect(await cardBody(page).evaluate((el) => el.scrollTop)).toBe(scrolled);
});

test("ten files of mixed kinds turn in order end to end, and back from deep in the run is the card", async ({
  page,
}, info) => {
  chromiumPhoneOnly(info);
  await mount(page, "ten");
  // The card lists its pictures first, then the rest as added.
  const order = [
    "tall-picture.png",
    "shot-b.png",
    "shot-c.png",
    "twelve-pages.pdf",
    "notes.txt",
    "todo.txt",
    "spec-b.pdf",
    "log.txt",
    "spec-c.pdf",
    "readme.txt",
  ];
  const scrolled = await scrollCard(page);
  await tap(
    page,
    page.getByRole("button", { name: "Open linked file tall-picture.png" }),
  );
  let view = await showing(page, "tall-picture.png, 1 of 10");
  // Swiped on as soon as each file is on show, while it may still be
  // loading: a person flicking through does not wait for the picture.
  for (let i = 1; i < order.length; i += 1) {
    await swipe(page, view, "next");
    view = await showing(page, `${order[i]}, ${i + 1} of 10`);
    const markUp = view.getByRole("button", { name: /^Mark up/ });
    await expect(markUp).toHaveCount(order[i].endsWith(".txt") ? 0 : 1);
  }
  await picture(page, info, "look-entropy-2-ten-last");
  // Next pressed again and again at the end does nothing: it is
  // aria-disabled, so the press is forced past Playwright's own wait.
  for (let i = 0; i < 4; i += 1) {
    await view
      .getByRole("button", { name: "Next file" })
      .click({ force: true });
  }
  view = await showing(page, "readme.txt, 10 of 10");
  // Deep in the run, the back swipe from the left edge is the card.
  const body = await view.getByTestId("card-file-body").boundingBox();
  if (!body) throw new Error("no file view");
  await drag(
    page,
    { x: 4, y: body.y + body.height / 2 },
    { x: 220, y: body.y + body.height / 2 },
  );
  await expect(card(page)).toBeVisible();
  expect(await cardBody(page).evaluate((el) => el.scrollTop)).toBe(scrolled);

  // From a file in the middle: Previous walks back to the first, and one
  // more Previous is the card.
  const notes = page.getByRole("button", {
    name: /^Open linked file notes\.txt/,
  });
  await notes.evaluate((el) => el.scrollIntoView({ block: "center" }));
  const there = await atRest(page);
  await tap(page, notes);
  view = await showing(page, "notes.txt, 5 of 10");
  for (let i = 4; i >= 1; i -= 1) {
    await reveal(page, view);
    await tap(page, view.getByRole("button", { name: "Previous file" }));
    view = await showing(page, `${order[i - 1]}, ${i} of 10`);
  }
  await swipe(page, view, "previous");
  await expect(card(page)).toBeVisible();
  expect(await cardBody(page).evaluate((el) => el.scrollTop)).toBe(there);
  // And back on the card itself goes nowhere odd: the card stays.
  await drag(page, { x: 4, y: 300 }, { x: 220, y: 300 });
  await expect(card(page)).toBeVisible();
});

test("a card with one file: 1 of 1, no turn either way but back to the card", async ({
  page,
}, info) => {
  chromiumPhoneOnly(info);
  await mount(page, "one");
  await tap(
    page,
    page.getByRole("button", { name: "Open linked file tall-picture.png" }),
  );
  let view = await showing(page, "tall-picture.png, 1 of 1");
  for (const name of ["Previous file", "Next file"]) {
    await expect(view.getByRole("button", { name })).toHaveAttribute(
      "aria-disabled",
      "true",
    );
  }
  await swipe(page, view, "next");
  view = await showing(page, "tall-picture.png, 1 of 1");
  await picture(page, info, "look-entropy-3-one-file");
  await swipe(page, view, "previous");
  await expect(card(page)).toBeVisible();
});

for (const [way, size] of [
  ["upright", { width: 375, height: 667 }],
  ["on its side", { width: 667, height: 375 }],
] as const) {
  test(`${way}: back while a turn waits is the card, the late answer opens nothing, and a tap after opens the file tapped`, async ({
    page,
  }, info) => {
    chromiumPhoneOnly(info);
    await page.setViewportSize(size);
    // Held until answered: Back lands while the turn waits however slow the
    // machine is, never only when it beats a clock.
    await mount(page, "ten", "held");
    await tap(
      page,
      page.getByRole("button", { name: "Open linked file tall-picture.png" }),
    );
    let view = await showing(page, "tall-picture.png, 1 of 10");
    await swipe(page, view, "next");
    // The turn waits on the desktop: its file is named, not yet shown.
    await expect(view.getByTestId("card-file-opening")).toBeVisible();
    await expect(view.getByTestId("card-file-position")).toHaveText(
      "shot-b.png, 2 of 10",
    );
    await reveal(page, view);
    await view.getByRole("button", { name: "Back" }).tap();
    await expect(card(page)).toBeVisible();
    await picture(page, info, `look-back-midturn-${size.width}x${size.height}`);
    // The desktop answers after: still the card, nothing opened.
    await answerTurn(page);
    await expect(card(page)).toBeVisible();
    await expect(shown(page)).toHaveCount(0);
    expect(await page.evaluate(() => window.__cardFiles)).toEqual([
      "open tall-picture.png",
    ]);

    // A tap after opens the file tapped, and it stays: no stale turn lands.
    const notes = page.getByRole("button", {
      name: /^Open linked file notes\.txt/,
    });
    await notes.evaluate((el) => el.scrollIntoView({ block: "center" }));
    await tap(page, notes);
    view = await showing(page, "notes.txt, 5 of 10");
    await answerTurn(page);
    view = await showing(page, "notes.txt, 5 of 10");
    await expect(view.getByTestId("card-file-opening")).toHaveCount(0);

    // The answer is what opens a turn's file, so its absence above is the
    // stop's doing: a turn nobody ended opens when answered.
    await swipe(page, view, "next");
    await expect(view.getByTestId("card-file-opening")).toBeVisible();
    await answerTurn(page);
    await showing(page, "todo.txt, 6 of 10");
  });
}

/** The desktop's answer to a held turn (`mount(…, "held")`). */
async function answerTurn(page: Page): Promise<void> {
  await page.evaluate(() => {
    if (window.__answerTurn === undefined)
      throw new Error("no held turn was ever made");
    window.__answerTurn();
  });
}

test("zoomed, a diagonal drag and swipes against the edge pan; Mark up then a swipe still turns", async ({
  page,
}, info) => {
  chromiumPhoneOnly(info);
  await mount(page, "three");
  await tap(
    page,
    page.getByRole("button", { name: "Open linked file tall-picture.png" }),
  );
  let view = await showing(page, "tall-picture.png, 1 of 3");
  const stage = view.getByTestId("image-stage");
  // Zoom is a double tap (DL-677 item 2).
  await page.waitForTimeout(350);
  await view.getByRole("img", { name: "tall-picture.png" }).dblclick();
  await expect(stage).toHaveAttribute("data-zoom", "250");
  // Mostly up and down: a pan, never a turn, wherever it lands.
  const box = await view.getByTestId("card-file-body").boundingBox();
  if (!box) throw new Error("no file view");
  await drag(
    page,
    { x: box.x + box.width * 0.7, y: box.y + box.height * 0.8 },
    { x: box.x + box.width * 0.5, y: box.y + box.height * 0.2 },
  );
  view = await showing(page, "tall-picture.png, 1 of 3");
  // Quick swipes next, many in a row, never skip a file: each turn waits on
  // the edge, so at most one turn lands, to the PDF.
  for (let i = 0; i < 10; i += 1) {
    await swipe(page, shown(page).first(), "next", 3);
  }
  await page.waitForTimeout(800);
  view = await settled(page);
  await expect(view.getByTestId("card-file-position")).toHaveText(
    /^(tall-picture\.png, 1|twelve-pages\.pdf, 2|notes\.txt, 3) of 3$/,
  );
  // Back to the picture, then Mark up, then a swipe: the swipe still turns.
  // Each step reads the file on show only once its turn is over; at most two.
  for (let step = 0; step < 3; step += 1) {
    view = await settled(page);
    const place = await view.getByTestId("card-file-position").textContent();
    if (place === "tall-picture.png, 1 of 3") break;
    await reveal(page, view);
    await tap(page, view.getByRole("button", { name: "Previous file" }));
  }
  view = await showing(page, "tall-picture.png, 1 of 3");
  // Back to fit by a double tap, which undoes the zoom.
  if (
    (await view.getByTestId("image-stage").getAttribute("data-zoom")) !== "100"
  ) {
    await page.waitForTimeout(350);
    await view.getByRole("img", { name: "tall-picture.png" }).dblclick();
  }
  await expect(view.getByTestId("image-stage")).toHaveAttribute(
    "data-zoom",
    "100",
  );
  await reveal(page, view);
  await tap(
    page,
    view.getByRole("button", { name: "Mark up tall-picture.png" }),
  );
  view = await showing(page, "tall-picture.png, 1 of 3");
  await swipe(page, view, "next");
  view = await showing(page, "twelve-pages.pdf, 2 of 3");
  await picture(page, info, "look-entropy-4-after-markup-swipe");
  expect(await page.evaluate(() => window.__cardFiles)).toContain(
    "mark up tall-picture.png",
  );
});

/** Two fingers spread around `at`, as quickly as a careless pinch. */
async function pinch(
  page: Page,
  at: Point,
  from: number,
  to: number,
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
  for (let i = 1; i <= 4; i += 1) {
    await cdp.send("Input.dispatchTouchEvent", {
      type: "touchMove",
      touchPoints: fingers(from + ((to - from) * i) / 4),
    });
  }
  await cdp.send("Input.dispatchTouchEvent", {
    type: "touchEnd",
    touchPoints: [],
  });
  await cdp.detach();
}

test("DL-677 used carelessly: tap mashing, pinch floods, Find with junk, and swipes mid-search leave every file whole, and a relaunch opens them again", async ({
  page,
}, info) => {
  chromiumPhoneOnly(info);
  const faults = collectPageErrors(page);
  await mount(page, "four");
  await tap(
    page,
    page.getByRole("button", { name: "Open linked file tall-picture.png" }),
  );
  let view = await showing(page, "tall-picture.png, 1 of 4");
  const body = await view.getByTestId("card-file-body").boundingBox();
  if (!body) throw new Error("no file view");
  const mid = { x: body.x + body.width / 2, y: body.y + body.height / 2 };

  // Mashed taps: whatever pairs into double taps zooms, and the controls end
  // in a state a single tap still flips.
  for (let i = 0; i < 9; i += 1) {
    await page.touchscreen.tap(mid.x + (i % 3), mid.y);
    await page.waitForTimeout(40 + (i % 4) * 60);
  }
  await page.waitForTimeout(700);
  const after = await view.getAttribute("data-controls");
  expect(after === "shown" || after === "hidden").toBe(true);
  await tapFile(page, view);
  await expect(view).toHaveAttribute(
    "data-controls",
    after === "shown" ? "hidden" : "shown",
  );

  // A flood of pinches never zooms past the bound, nor the page itself.
  const stage = view.getByTestId("image-stage");
  for (let i = 0; i < 8; i += 1) await pinch(page, mid, 20, 300);
  const zoom = Number(await stage.getAttribute("data-zoom"));
  expect(zoom).toBeGreaterThan(100);
  expect(zoom).toBeLessThanOrEqual(800);
  expect(await page.evaluate(() => window.visualViewport?.scale ?? 1)).toBe(1);
  // And pinched back all the way, it stops at fit, never below.
  for (let i = 0; i < 8; i += 1) await pinch(page, mid, 300, 20);
  await expect(stage).toHaveAttribute("data-zoom", "100");
  await swipe(page, view, "next");

  // The PDF: junk in Find, then a real search, then a swipe mid-search.
  view = await showing(page, "twelve-pages.pdf, 2 of 4");
  await expect(
    view.locator('[data-pdf-page="1"][data-drawn="drawn"]'),
  ).toHaveCount(1, { timeout: 30_000 });
  await reveal(page, view);
  await tap(page, view.getByRole("button", { name: "Find in this file" }));
  const box = view.getByRole("searchbox", { name: "Find in this file" });
  await box.fill("x".repeat(2000));
  await expect(view.getByTestId("find-count")).toHaveText("No matches", {
    timeout: 15_000,
  });
  await box.fill("🦊🦊 \u0000 <b>fox</b>");
  await expect(view.getByTestId("find-count")).toHaveText("No matches", {
    timeout: 15_000,
  });
  // Typed fast, letter by letter: only the last search answers.
  await box.fill("");
  await box.pressSequentially("fixture page", { delay: 15 });
  await expect(view.getByTestId("find-count")).toHaveText("1 of 12", {
    timeout: 15_000,
  });
  for (let i = 0; i < 15; i += 1) await box.press("Enter");
  await expect(view.getByTestId("find-count")).toHaveText("4 of 12", {
    timeout: 15_000,
  });
  await page.keyboard.press("Escape");
  await swipe(page, view, "next");

  // The Markdown file: no marks were left behind by the PDF's search.
  view = await showing(page, "plan.md, 3 of 4");
  expect(
    await page.evaluate(
      () =>
        (CSS as unknown as { highlights: Map<string, unknown> }).highlights
          .size,
    ),
  ).toBe(0);
  await reveal(page, view);
  await tap(page, view.getByRole("button", { name: "Find in this file" }));
  await view
    .getByRole("searchbox", { name: "Find in this file" })
    .fill("viewer");
  await expect(view.getByTestId("find-count")).toHaveText("1 of 3", {
    timeout: 15_000,
  });
  // A swipe while Find is open still turns, and the next file starts clean.
  await swipe(page, view, "next");
  view = await showing(page, "viewer.ts, 4 of 4");
  await expect(view.getByTestId("find-bar")).toHaveCount(0);
  await picture(page, info, "look-entropy-5-dl677-after-abuse");

  // The back swipe from the left edge, then a relaunch: the card's files
  // open again, as new, edge to edge, controls hidden.
  await drag(page, { x: 4, y: mid.y }, { x: 220, y: mid.y });
  await expect(card(page)).toBeVisible();
  await page.reload({ waitUntil: "load" });
  await mount(page, "four");
  await tap(
    page,
    page.getByRole("button", { name: "Open linked file tall-picture.png" }),
  );
  view = await showing(page, "tall-picture.png, 1 of 4");
  await expect(view).toHaveAttribute("data-controls", "hidden");
  await expect(view.getByRole("img", { name: "tall-picture.png" })).toBeVisible(
    {
      timeout: 30_000,
    },
  );
  expect(faults).toEqual([]);
});
