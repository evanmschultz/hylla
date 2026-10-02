import AxeBuilder from "@axe-core/playwright";
import { expect, type Locator, type Page, test } from "@playwright/test";
import { BACKEND_URL } from "./backend";
import { collectBrowserErrors } from "./console-collectors";
import { expectInsideScroller } from "./steady";

/**
 * Files a board card links to, opened from its panel against the LIVE
 * devserver: the bytes come from `/attachment` reading the linked file on
 * disk, never a copy. The phone app renders this same screen, so every
 * viewport runs it.
 *
 * SEED CONTRACT — `fixtures/e2e-seed-board.json` writes one card per viewport
 * project keyed `e2e-attach-<project>`, linking a PNG, a Markdown file and a
 * twelve-page PDF, and one keyed `e2e-trust-<project>`, linking one PDF that
 * only that project uses.
 *
 * TRUST — the backend holds a file's bytes back until the person has said
 * they trust that file, and keeps the answer per file. The three shared files
 * are answered "trusted" over the backend's own route before the page loads,
 * which every project may do at once since none ever answers otherwise. The
 * asking itself is driven through the page, on the per-project file, which is
 * put back to "not asked" first so a retry starts where the first try did.
 */

const KANBAN_URL = "/kanban.html";
const IMAGE = "128x128.png";
const TEXT = "README.md";
/** Written by `fixtures/make-twelve-pages.py`; its font is not embedded. */
const PDF = "twelve-pages.pdf";
const PDF_PAGES = 12;

interface FreeCard {
  id: string;
  title: string;
  column: string;
  attachments: { attachment_id: string; file_name: string }[];
}

async function seededCard(
  page: Page,
  key: string,
  project: string,
): Promise<FreeCard> {
  const res = await page.request.get(`${BACKEND_URL}/kanban_board`);
  expect(res.ok(), `GET /kanban_board → ${res.status()}`).toBe(true);
  const card = (
    (await res.json()) as { free_cards: FreeCard[] }
  ).free_cards.find((c) => c.id.endsWith(`/${key}-${project}`));
  if (card === undefined)
    throw new Error(
      `no ${key} card seeded for ${project}; the devserver runs without --seed-board`,
    );
  return card;
}

/** The person's answer about one linked file, as the page would send it. */
async function answerTrust(
  page: Page,
  attachmentId: string,
  decision: "trusted" | "denied",
): Promise<{ path: string; state: string }> {
  const res = await page.request.post(`${BACKEND_URL}/attachment_trust`, {
    data: { id: attachmentId, decision },
  });
  expect(res.ok(), `POST /attachment_trust → ${res.status()}`).toBe(true);
  return res.json();
}

/** The card of files every project shares, each already trusted. */
async function attachCard(page: Page, project: string): Promise<FreeCard> {
  const card = await seededCard(page, "e2e-attach", project);
  for (const a of card.attachments) {
    await answerTrust(page, a.attachment_id, "trusted");
  }
  return card;
}

/** What the backend says when asked for a file's bytes. */
async function backendRead(
  page: Page,
  attachmentId: string,
): Promise<{ status: number; state?: string }> {
  const res = await page.request.get(`${BACKEND_URL}/attachment`, {
    params: { id: attachmentId },
  });
  if (res.ok()) return { status: res.status() };
  const body = (await res.json()) as { trust?: { state?: string } };
  return { status: res.status(), state: body.trust?.state };
}

async function openPanel(page: Page, card: FreeCard) {
  await page.goto(KANBAN_URL);
  const button = page.locator(
    `[data-column="${card.column}"] [data-board-card-id="${card.id}"]`,
  );
  await expect(button).toBeVisible({ timeout: 30_000 });
  await button.click();
  const detail = page.getByTestId("kanban-card-detail");
  await expect(detail).toBeVisible();
  return { button, detail };
}

type PinWindow = Window & {
  __pin?: { seen: boolean[]; stop: () => boolean[] };
};

/** Frames with no further change before the held facts count as at rest. */
const PIN_REST_FRAMES = 12;

/**
 * Every state the held facts' `data-pinned` passed through while `action` ran
 * and until the pin and the room it is decided from both rested. At one
 * width, one change is a decision; more is a pin that flips back and forth
 * and ends where the last event happened to leave it.
 */
async function pinChanges(
  page: Page,
  action: () => Promise<void>,
): Promise<boolean[]> {
  await page.evaluate(() => {
    const el = document.querySelector('[data-testid="file-trust-pinned"]');
    if (el === null) throw new Error("the held facts are not on the page");
    const seen: boolean[] = [];
    // Per record, not per callback: two flips inside one task arrive together.
    const observer = new MutationObserver((records) => {
      for (const r of records) seen.push(r.oldValue === null);
    });
    observer.observe(el, {
      attributeFilter: ["data-pinned"],
      attributeOldValue: true,
    });
    (window as PinWindow).__pin = {
      seen,
      stop: () => {
        observer.disconnect();
        return seen;
      },
    };
  });
  await action();
  return page.evaluate(
    (rest) =>
      new Promise<boolean[]>((resolve, reject) => {
        const pin = (window as PinWindow).__pin;
        if (pin === undefined) {
          reject(new Error("the pin was not being watched"));
          return;
        }
        // The room is part of rest: a resized window reflows over several
        // frames, and the pin rightly follows the room on each of them.
        const state = () =>
          `${pin.seen.length} ${document.querySelector('[data-testid="file-trust-prompt"]')?.clientHeight}`;
        let last = state();
        let quiet = 0;
        const tick = () => {
          const now = state();
          if (now === last) quiet += 1;
          else {
            last = now;
            quiet = 0;
          }
          if (quiet >= rest) resolve(pin.stop());
          else requestAnimationFrame(tick);
        };
        requestAnimationFrame(tick);
      }),
    PIN_REST_FRAMES,
  );
}

test.describe("board card linked files (live devserver)", () => {
  test("shows the card's files, opens each in the viewer, and closes back to the card", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const card = await attachCard(page, project);
    expect(card.attachments.map((a) => a.file_name).sort()).toEqual(
      [IMAGE, TEXT, PDF].sort(),
    );

    const { button, detail } = await openPanel(page, card);
    // The board says the card carries files before it is opened.
    await expect(button.getByTestId("kanban-card-files")).toHaveText(
      "3 linked files",
    );

    const files = detail.getByRole("region", { name: "Linked files (3)" });
    await expect(files).toContainText("Nothing is copied.");
    const thumb = files.getByRole("button", {
      name: `Open linked file ${IMAGE}`,
    });
    // The thumbnail is the file's real bytes, decoded by the browser.
    await expect
      .poll(() =>
        thumb
          .locator("img")
          .evaluate(
            (img: HTMLImageElement) => img.complete && img.naturalWidth,
          ),
      )
      .toBe(128);
    await page.screenshot({
      path: testInfo.outputPath(`board-attachments-card-${project}.png`),
    });

    // Image: the viewer shows it; Back returns to the card, focus on the file.
    await thumb.click();
    const viewer = page.getByTestId("attachment-viewer");
    await expect(viewer).toBeVisible();
    const shown = viewer.getByRole("img", { name: IMAGE });
    await expect
      .poll(() =>
        shown.evaluate(
          (img: HTMLImageElement) => img.complete && img.naturalWidth,
        ),
      )
      .toBe(128);
    const axe = await new AxeBuilder({ page })
      .include('[data-testid="attachment-viewer"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await page.screenshot({
      path: testInfo.outputPath(`board-attachments-image-${project}.png`),
    });
    await viewer.getByRole("button", { name: "Back to card" }).click();
    await expect(viewer).toBeHidden();
    await expect(detail).toBeVisible();
    await expect(thumb).toBeFocused();

    // Text: shown as text, and Escape is the same way back.
    const chip = files.getByRole("button", {
      name: new RegExp(`^Open linked file ${TEXT.replace(".", "\\.")}, `),
    });
    await chip.click();
    await expect(viewer).toBeVisible();
    await expect(viewer.getByTestId("attachment-text")).toContainText(
      "--seed-board",
    );
    await page.screenshot({
      path: testInfo.outputPath(`board-attachments-text-${project}.png`),
    });
    await page.keyboard.press("Escape");
    await expect(viewer).toBeHidden();
    await expect(detail).toBeVisible();
    await expect(chip).toBeFocused();

    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("shows a PDF in Hylla's viewer: pages drawn as they come near, zoom, keys, and back to the card", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const card = await attachCard(page, project);
    const { detail } = await openPanel(page, card);
    const files = detail.getByRole("region", { name: "Linked files (3)" });
    const chip = files.getByRole("button", {
      name: new RegExp(`^Open linked file ${PDF.replace(".", "\\.")}, `),
    });

    // Everything pdf.js loads must come from the app or its backend: the
    // viewer has to work offline and under the shipped CSP.
    const requested: string[] = [];
    page.on("request", (r) => requested.push(r.url()));
    await chip.click();

    const viewer = page.getByTestId("attachment-viewer");
    const pdf = viewer.getByTestId("attachment-pdf");
    const count = viewer.getByTestId("pdf-page-count");
    const zoom = viewer.getByTestId("pdf-zoom");
    await expect(count).toHaveText(`Page 1 of ${PDF_PAGES}`);
    const pageN = (n: number) => pdf.locator(`[data-pdf-page="${n}"]`);
    await expect(pageN(1)).toHaveAttribute("data-drawn", "drawn");
    // The page's own words, from the file: selectable, and read aloud.
    await expect(pageN(1).locator(".hylla-pdf-text")).toContainText(
      `Hylla PDF fixture page 1 of ${PDF_PAGES}`,
    );
    // The picture is real ink, not a blank canvas.
    expect(await inkOn(pageN(1))).toBeGreaterThan(500);
    // A page well below the part on screen holds its place, undrawn.
    await expect(pageN(PDF_PAGES)).toHaveAttribute("data-drawn", "waiting");
    expect(await pdf.locator("canvas").count()).toBeLessThan(PDF_PAGES);

    const origins = new Set(requested.map((u) => new URL(u).origin));
    const allowed = new Set([
      new URL(page.url()).origin,
      new URL(BACKEND_URL).origin,
    ]);
    expect([...origins].filter((o) => !allowed.has(o))).toEqual([]);
    expect(requested.some((u) => /pdf\.worker/.test(u))).toBe(true);
    // The fixture embeds no font. Its ZapfDingbats line has no device font
    // to fall back on, so the app's own copy is fetched; its Helvetica is
    // the device's, and the GPL stand-in pdf.js carries is never asked for.
    const pdfjsData = () =>
      requested
        .map((u) => new URL(u).pathname)
        .filter((p) => p.startsWith("/pdfjs/"));
    await expect
      .poll(pdfjsData)
      .toContain("/pdfjs/standard_fonts/FoxitDingbats.pfb");
    expect(pdfjsData().filter((p) => /Liberation|\.ttf$/.test(p))).toEqual([]);

    const axe = await new AxeBuilder({ page })
      .include('[data-testid="attachment-viewer"]')
      .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
      .analyze();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await page.screenshot({
      path: testInfo.outputPath(`board-attachments-pdf-first-${project}.png`),
    });

    // Scrolling brings a later page in and lets the first one go.
    await pageN(9).scrollIntoViewIfNeeded();
    await expect(pageN(9)).toHaveAttribute("data-drawn", "drawn");
    await expect(pageN(9).locator(".hylla-pdf-text")).toContainText(
      `Hylla PDF fixture page 9 of ${PDF_PAGES}`,
    );
    expect(await inkOn(pageN(9))).toBeGreaterThan(500);
    await expect(count).toHaveText(new RegExp(`^Page [89] of ${PDF_PAGES}$`));
    await expect(pageN(1)).toHaveAttribute("data-drawn", "waiting");
    expect(await pageAboveControls(viewer)).toBe(0);
    expect(await inkAboveControls(page, viewer)).toBe(0);
    await page.screenshot({
      path: testInfo.outputPath(`board-attachments-pdf-later-${project}.png`),
    });

    // Zoom: the page grows at once and is drawn again, sharper, when it rests.
    const widthOf = (n: number) =>
      pageN(n).evaluate((el) => el.getBoundingClientRect().width);
    const pixelsOf = (n: number) =>
      pageN(n)
        .locator("canvas")
        .evaluate((c: HTMLCanvasElement) => c.width);
    const fitWidth = await widthOf(9);
    const fitPixels = await pixelsOf(9);
    await viewer.getByRole("button", { name: "Zoom in" }).click();
    await expect(zoom).toHaveText("125%");
    expect(await widthOf(9)).toBeCloseTo(fitWidth * 1.25, 0);
    await expect.poll(() => pixelsOf(9)).toBeGreaterThan(fitPixels);
    // The controls stay in view while the wider page scrolls.
    await expect(viewer.getByRole("toolbar")).toBeInViewport({ ratio: 1 });

    // A two-finger spread on the page zooms it further.
    await pageN(9).evaluate((el) => {
      const box = el.getBoundingClientRect();
      const y = box.top + 40;
      const finger = (type: string, pointerId: number, x: number) =>
        el.dispatchEvent(
          new PointerEvent(type, {
            pointerId,
            pointerType: "touch",
            clientX: x,
            clientY: y,
            bubbles: true,
          }),
        );
      finger("pointerdown", 1, box.left + 100);
      finger("pointerdown", 2, box.left + 150);
      finger("pointermove", 2, box.left + 200);
      finger("pointerup", 2, box.left + 200);
      finger("pointerup", 1, box.left + 100);
    });
    await expect(zoom).toHaveText("250%");
    // Drawn again at the new size, not the old picture stretched.
    await expect.poll(() => pixelsOf(9)).toBeGreaterThan(fitPixels * 2.4);
    // Taken first, so a strip the checks below refuse can be looked at.
    await page.screenshot({
      path: testInfo.outputPath(`board-attachments-pdf-zoomed-${project}.png`),
    });
    expect(await pageAboveControls(viewer)).toBe(0);
    expect(await inkAboveControls(page, viewer)).toBe(0);
    await viewer.getByRole("button", { name: "Fit width" }).click();
    await expect(zoom).toHaveText("100%");
    expect(await widthOf(9)).toBeCloseTo(fitWidth, 0);

    // Keyboard: the file region takes focus and End reaches the last page.
    const body = viewer.getByTestId("attachment-viewer-body");
    await body.focus();
    await page.keyboard.press("End");
    await expect(count).toHaveText(`Page ${PDF_PAGES} of ${PDF_PAGES}`);
    await expect(pageN(PDF_PAGES)).toHaveAttribute("data-drawn", "drawn");

    await viewer.getByRole("button", { name: "Back to card" }).click();
    await expect(viewer).toBeHidden();
    await expect(detail).toBeVisible();
    await expect(chip).toBeFocused();

    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("asks before it opens a file, keeps the answer, and shows nothing of the file until trusted", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const file = `ask-first-${project}.pdf`;
    // With its source, so the refusals this test causes can be told from
    // anything else the browser reports.
    const errors = collectBrowserErrors(page, { withSource: true });
    const card = await seededCard(page, "e2e-trust", project);
    const [attachment] = card.attachments;
    expect(card.attachments.map((a) => a.file_name)).toEqual([file]);
    // Back to "not asked", whatever an earlier try left: answer, then undo.
    const { path } = await answerTrust(
      page,
      attachment.attachment_id,
      "denied",
    );
    const undone = await page.request.post(`${BACKEND_URL}/file_trust_revoke`, {
      data: { path },
    });
    expect(await undone.json()).toBe(true);
    expect(await backendRead(page, attachment.attachment_id)).toEqual({
      status: 403,
      state: "unknown",
    });

    const requested: string[] = [];
    page.on("request", (r) => requested.push(r.url()));
    const { detail } = await openPanel(page, card);
    const files = detail.getByRole("region", { name: "Linked files (1)" });
    const chip = files.getByRole("button", {
      name: new RegExp(`^Open linked file ${file.replace(".", "\\.")}, `),
    });
    await chip.click();

    // The question, in the viewer's own window, with what Hylla knows.
    const viewer = page.getByTestId("attachment-viewer");
    const prompt = viewer.getByTestId("file-trust-prompt");
    await expect(prompt).toBeVisible();
    await expect(viewer).toHaveAttribute("data-mode", "ask");
    await expect(
      viewer.getByRole("heading", { name: "Trust this file?" }),
    ).toBeVisible();
    await expect(prompt).toHaveAttribute("data-trust-state", "unknown");
    await expect(prompt.getByTestId("file-trust-path")).toHaveText(path);
    expect(path.endsWith(`/app/tests/e2e/fixtures/${file}`)).toBe(true);
    const facts = prompt.getByTestId("file-trust-facts");
    await expect(facts).toContainText(file);
    await expect(facts).toContainText("PDF (application/pdf)");
    await expect(facts).toContainText("e2e-orchestrator");
    await expect(facts).toContainText(`the card “${card.title}”`);

    // Nothing of the file is on the page, and nothing that draws one loaded.
    await expect(viewer.getByTestId("attachment-pdf")).toHaveCount(0);
    await expect(viewer.getByTestId("attachment-viewer-body")).toHaveCount(0);
    await expect(viewer.locator("canvas, iframe, embed, object")).toHaveCount(
      0,
    );
    // The page imports the worker's address (`?url`) at load; the worker
    // itself is fetched only when a PDF is opened.
    const drawing = () =>
      requested.filter(
        (u) =>
          /\/pdfjs\//.test(u) || (/pdf\.worker/.test(u) && !u.endsWith("?url")),
      );
    expect(drawing()).toEqual([]);

    // The safe answer holds focus; both answers and the explanation are
    // large enough to press.
    const deny = viewer.getByRole("button", { name: "Don't open" });
    const allow = viewer.getByRole("button", { name: "Trust and open" });
    const why = prompt.getByTestId("file-trust-why");
    await expect(deny).toBeFocused();
    for (const target of [deny, allow, why.locator("summary")]) {
      // The laid-out height: the dialog is still scaling in, which shrinks
      // what a bounding box reports.
      const height = await target.evaluate(
        (el: HTMLElement) => el.offsetHeight,
      );
      expect(height).toBeGreaterThanOrEqual(44);
    }
    // Every answer is on screen without scrolling the page.
    await expect(deny).toBeInViewport({ ratio: 1 });
    await expect(allow).toBeInViewport({ ratio: 1 });
    const scan = async () => {
      // A window still fading in is judged on colours it never rests at.
      await page.evaluate(() =>
        Promise.all(document.getAnimations().map((a) => a.finished)),
      );
      return new AxeBuilder({ page })
        .include('[data-testid="attachment-viewer"]')
        .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
        .analyze();
    };
    let axe = await scan();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await page.screenshot({
      path: testInfo.outputPath(`trust-prompt-closed-${project}.png`),
    });

    // At 150% the app lays the page out two thirds as large and scales it
    // up, so this is the question as a zoomed reader meets it.
    const full = page.viewportSize();
    if (full === null) throw new Error("the project sets no viewport");
    const zoomed = {
      width: Math.round(full.width / 1.5),
      height: Math.round(full.height / 1.5),
    };
    const fits = async () => {
      const title = viewer.getByRole("heading", { name: "Trust this file?" });
      for (const part of [title, deny, allow]) {
        await expect(part).toBeInViewport({ ratio: 1 });
      }
      // Nothing runs off the side, in the window or in the part that scrolls.
      for (const box of [viewer, prompt]) {
        expect(
          await box.evaluate((el) => el.scrollWidth - el.clientWidth),
        ).toBeLessThanOrEqual(0);
      }
    };
    await page.setViewportSize(zoomed);
    await fits();
    await page.screenshot({
      path: testInfo.outputPath(`trust-prompt-closed-150-${project}.png`),
    });

    // The explanation opens from the keyboard, comes into view, and ends by
    // asking for help.
    await expect(why).not.toHaveAttribute("open", "");
    await why.locator("summary").focus();
    await page.keyboard.press("Enter");
    await expect(why).toHaveAttribute("open", "");
    await expect(why.locator("li").first()).toHaveText(
      "A file can carry code that attacks the program that opens it.",
    );
    await expect(why.locator("li").first()).toBeInViewport({ ratio: 1 });
    await fits();
    await page.screenshot({
      path: testInfo.outputPath(`trust-prompt-why-150-${project}.png`),
    });
    // An iPhone 17 Pro at 150%: the reasons outgrow the room and scroll.
    // Which file, and where it is, stay in view however far: read to the
    // end, the answer is still about a named file.
    // Watched to rest, here and below: a new size is laid out over the frames
    // after the call that asks for it returns. From a wider window the facts
    // are held already, the room dips on the way, and they are rightly let go
    // for those frames: a check made then reads a screen nobody is left with.
    await pinChanges(page, () =>
      page.setViewportSize({ width: 268, height: 583 }),
    );
    const held = prompt.getByTestId("file-trust-pinned");
    await expect(held).toHaveAttribute("data-pinned", "");
    const scrolled = await prompt.evaluate((el) => {
      el.scrollTop = el.scrollHeight;
      return el.scrollTop;
    });
    // It scrolled, so the facts were held, not merely never moved.
    expect(scrolled).toBeGreaterThan(40);
    await expectInsideScroller(page, "file-trust-pinned", "file-trust-prompt");
    await expect(held.getByText(file, { exact: true })).toBeInViewport({
      ratio: 1,
    });
    await expect(prompt.getByTestId("file-trust-path")).toBeInViewport({
      ratio: 1,
    });
    await fits();
    await page.screenshot({
      path: testInfo.outputPath(`trust-prompt-why-scrolled-150-${project}.png`),
    });
    // Where the room under the facts is within their own padding of what a
    // reason needs, holding them must not change the answer: a decision that
    // turns on its own result flips with every resize and rests by luck.
    // `spare` is that room, counted without the facts' padding.
    const room = () =>
      prompt.evaluate((el) => {
        const pinned = el.querySelector<HTMLElement>(
          '[data-testid="file-trust-pinned"]',
        );
        const heading = el.querySelector<HTMLElement>("summary");
        const line = el.querySelector<HTMLElement>("li");
        if (pinned === null || heading === null || line === null)
          throw new Error("the prompt is missing a part");
        const pad = Number.parseFloat(getComputedStyle(pinned).paddingBottom);
        const needs =
          heading.offsetHeight +
          Number.parseFloat(getComputedStyle(line).lineHeight);
        return {
          scroller: el.clientHeight,
          pad,
          spare: el.clientHeight - (pinned.offsetHeight - pad) - needs,
        };
      });
    const tall = await room();
    expect(tall.pad).toBeGreaterThan(0);
    await pinChanges(page, () =>
      page.setViewportSize({ width: 268, height: 543 }),
    );
    // How much of each px of screen the part that scrolls gets.
    const share = (tall.scroller - (await room()).scroller) / 40;
    expect(share).toBeGreaterThan(0.5);
    for (const part of [0.25, 0.5, 0.75]) {
      const height = 583 - Math.round((tall.spare - tall.pad * part) / share);
      const seen = await pinChanges(page, () =>
        page.setViewportSize({ width: 268, height }),
      );
      // The height really is on the edge, so a steady pin here means something.
      const { spare } = await room();
      expect(spare).toBeGreaterThanOrEqual(0);
      expect(spare).toBeLessThan(tall.pad);
      expect(
        seen.length,
        `at ${height}px the pin went ${JSON.stringify(seen)}`,
      ).toBeLessThanOrEqual(1);
    }
    // On a screen too short to show a reason under the held facts, they are
    // not held: the reasons would otherwise never be readable at all.
    await page.setViewportSize({ width: 250, height: 445 });
    await expect(held).not.toHaveAttribute("data-pinned");
    await prompt.evaluate((el) => {
      el.scrollTop = 0;
    });
    await page.setViewportSize(zoomed);
    await page.setViewportSize(full);
    const contribute = why.getByTestId("file-trust-contribute");
    await contribute.scrollIntoViewIfNeeded();
    await expect(contribute).toBeInViewport({ ratio: 1 });
    await expect(contribute).toHaveText("github.com/evanmschultz/hylla");
    await fits();
    axe = await scan();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await page.screenshot({
      path: testInfo.outputPath(`trust-prompt-why-${project}.png`),
    });

    // Escape answers nothing.
    await page.keyboard.press("Escape");
    await expect(viewer).toBeHidden();
    await expect(chip).toBeFocused();
    expect((await backendRead(page, attachment.attachment_id)).state).toBe(
      "unknown",
    );

    // "Don't open" is kept, on the backend, and the file says so calmly.
    await chip.click();
    await viewer.getByRole("button", { name: "Don't open" }).click();
    await expect(viewer).toBeHidden();
    await expect(chip).toBeFocused();
    expect(await backendRead(page, attachment.attachment_id)).toEqual({
      status: 403,
      state: "denied",
    });
    await chip.click();
    const calm = viewer.getByTestId("file-trust-denied");
    await expect(calm).toContainText("You chose not to open this file.");
    await expect(viewer.getByTestId("file-trust-prompt")).toHaveCount(0);
    await expect(viewer.locator("canvas")).toHaveCount(0);
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    axe = await scan();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await page.screenshot({
      path: testInfo.outputPath(`trust-denied-${project}.png`),
    });

    // Still nothing that draws a PDF has been fetched.
    expect(drawing()).toEqual([]);

    // The way back: decide again, trust it, and the file is drawn.
    await calm.getByRole("button", { name: "Decide again" }).click();
    await expect(viewer.getByTestId("file-trust-prompt")).toHaveAttribute(
      "data-trust-state",
      "denied",
    );
    await expect(
      viewer.getByRole("button", { name: "Don't open" }),
    ).toBeFocused();
    await viewer.getByRole("button", { name: "Trust and open" }).click();
    const pdf = viewer.getByTestId("attachment-pdf");
    await expect(viewer.getByTestId("pdf-page-count")).toHaveText(
      "Page 1 of 1",
    );
    const first = pdf.locator('[data-pdf-page="1"]');
    await expect(first).toHaveAttribute("data-drawn", "drawn");
    await expect(first.locator(".hylla-pdf-text")).toContainText(
      `Ask-first fixture for ${project}.`,
    );
    // Two lines of words: fewer dark pixels than a full page, never none.
    expect(await inkOn(first)).toBeGreaterThan(100);
    // What the checks above looked for is what a drawn PDF does fetch.
    expect(drawing().some((u) => /pdf\.worker/.test(u))).toBe(true);
    expect((await backendRead(page, attachment.attachment_id)).status).toBe(
      200,
    );
    await viewer.getByRole("button", { name: "Back to card" }).click();
    await expect(viewer).toBeHidden();

    // Trusted: the next open goes straight to the file.
    await chip.click();
    await expect(first).toHaveAttribute("data-drawn", "drawn");
    await expect(viewer.getByTestId("file-trust-prompt")).toHaveCount(0);

    // The only errors are the browser reporting the reads the backend
    // held back, and there were some: the page did ask.
    const heldBack = errors.filter(
      (e) => /\/attachment\?id=/.test(e) && /\b403\b/.test(e),
    );
    expect(heldBack.length).toBeGreaterThan(0);
    const other = errors.filter((e) => !heldBack.includes(e));
    expect(other, other.join("\n")).toHaveLength(0);
  });
});

test("serves pdf.js its data files from the app, and never the GPL font it carries", async ({
  page,
}) => {
  const head = async (path: string) => {
    const res = await page.request.get(path);
    return {
      type: res.headers()["content-type"] ?? "",
      start: (await res.body()).subarray(0, 4).toString("latin1"),
    };
  };
  // A Foxit font, a character map and the no-WebAssembly image decoder.
  const foxit = await head("/pdfjs/standard_fonts/FoxitSymbol.pfb");
  expect(foxit.type).toBe("application/octet-stream");
  expect((await head("/pdfjs/cmaps/UniJIS-UTF16-H.bcmap")).type).toBe(
    "application/octet-stream",
  );
  expect((await head("/pdfjs/wasm/openjpeg_nowasm_fallback.js")).type).toBe(
    "text/javascript",
  );
  // Liberation Sans is GPL. A TrueType file starts with these four bytes;
  // whatever answers at its path must not be one.
  for (const gpl of [
    "/pdfjs/standard_fonts/LiberationSans-Regular.ttf",
    "/pdfjs/standard_fonts/LiberationSans-Bold.ttf",
    "/pdfjs/standard_fonts/LICENSE_LIBERATION",
  ]) {
    const got = await head(gpl);
    expect(got.type, gpl).not.toMatch(/font|octet-stream/);
    expect(got.start, gpl).not.toBe("\x00\x01\x00\x00");
    expect(got.start, gpl).not.toBe("LICE");
  }
  // Nothing outside the declared folders is reachable through the route.
  const outside = await head("/pdfjs/wasm/..%2Fpackage.json");
  expect(outside.start).not.toBe('{\n  "');
});

/**
 * How far the part of any page that can be seen reaches above the bottom of
 * the PDF controls, in CSS pixels; zero when no page shows over or above
 * them. A page showing there reads as a stray strip of text by the page
 * count.
 */
function pageAboveControls(viewer: Locator): Promise<number> {
  return viewer.evaluate((root) => {
    const body = root
      .querySelector('[data-testid="attachment-viewer-body"]')
      ?.getBoundingClientRect();
    const bar = root.querySelector('[role="toolbar"]')?.getBoundingClientRect();
    if (!body || !bar) return Number.NaN;
    let worst = 0;
    let seen = 0;
    for (const page of root.querySelectorAll("[data-pdf-page]")) {
      const box = page.getBoundingClientRect();
      // Only the part the file region does not clip can be seen.
      const top = Math.max(box.top, body.top);
      if (Math.min(box.bottom, body.bottom) <= top) continue;
      seen += 1;
      worst = Math.max(worst, bar.bottom - top);
    }
    // No page on screen would make the answer empty, not clean.
    return seen === 0 ? Number.NaN : worst;
  });
}

/**
 * How many pixels in the first rows of the PDF controls are not the viewer's
 * own background. Boxes cannot see this: when the viewer sits on a part
 * pixel, a page can paint into the row the controls start in while every box
 * still says they touch.
 */
async function inkAboveControls(page: Page, viewer: Locator): Promise<number> {
  const strip = await viewer.evaluate((root) => {
    const bar = root.querySelector('[role="toolbar"]')?.getBoundingClientRect();
    if (!bar) return null;
    return {
      // Clear of rounded corners; the rows sit in the controls' padding,
      // above anything they draw.
      x: Math.ceil(bar.left) + 8,
      y: Math.floor(bar.top),
      width: Math.floor(bar.width) - 16,
      height: 3,
      background: getComputedStyle(root).backgroundColor,
    };
  });
  if (strip === null) return Number.NaN;
  const { background, ...clip } = strip;
  const shot = (await page.screenshot({ clip })).toString("base64");
  return page.evaluate(
    async ({ shot, background }) => {
      const image = new Image();
      image.src = `data:image/png;base64,${shot}`;
      await image.decode();
      const canvas = document.createElement("canvas");
      canvas.width = image.naturalWidth;
      canvas.height = image.naturalHeight;
      const ctx = canvas.getContext("2d");
      if (!ctx) return Number.NaN;
      // The same canvas turns the CSS colour into the bytes to compare with.
      ctx.fillStyle = background;
      ctx.fillRect(0, 0, 1, 1);
      const want = ctx.getImageData(0, 0, 1, 1).data;
      ctx.drawImage(image, 0, 0);
      const { data } = ctx.getImageData(0, 0, canvas.width, canvas.height);
      let off = 0;
      for (let i = 0; i < data.length; i += 4) {
        if (
          Math.abs(data[i] - want[0]) > 3 ||
          Math.abs(data[i + 1] - want[1]) > 3 ||
          Math.abs(data[i + 2] - want[2]) > 3
        ) {
          off += 1;
        }
      }
      return off;
    },
    { shot, background },
  );
}

/** How many clearly dark pixels the page's picture holds. */
function inkOn(pdfPage: Locator): Promise<number> {
  return pdfPage.locator("canvas").evaluate((canvas: HTMLCanvasElement) => {
    const ctx = canvas.getContext("2d");
    if (!ctx) return 0;
    const { data } = ctx.getImageData(0, 0, canvas.width, canvas.height);
    let dark = 0;
    for (let i = 0; i < data.length; i += 4) {
      if (data[i + 3] > 200 && data[i] + data[i + 1] + data[i + 2] < 200) {
        dark += 1;
      }
    }
    return dark;
  });
}
