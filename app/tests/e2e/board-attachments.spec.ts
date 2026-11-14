import { AxeBuilder } from "./a11y-scan";
import { BACKEND_URL } from "./backend";
import { boardTile } from "./board-tile";
import { collectBrowserErrors } from "./console-collectors";
import { expect, type Page, test } from "./protocol-capture";
import { expectInsideScroller } from "./steady";

/**
 * Files a board card links to, from its panel against the LIVE devserver:
 * thumbnails are the linked file's own bytes from `/attachment`, never a
 * copy, and every file opens where every file in the app opens (DL-456). The
 * phone app renders this same screen, so every viewport runs it.
 *
 * This page is the board alone, with no file viewer of its own to open in:
 * what it can show is the question asked first, the answer kept, and that the
 * file opens in the app. The file opening in the app's own viewer is the
 * real-app tier's (`tests/real-app/board.test.ts`).
 *
 * SEED CONTRACT — `fixtures/e2e-seed-board.json` writes one card per viewport
 * project keyed `e2e-attach-<project>`, linking a PNG, a Markdown file and a
 * twelve-page PDF, and one keyed `e2e-trust-<project>`, linking one PDF that
 * only that project uses.
 *
 * TRUST — the backend holds a file back until the person has said they trust
 * that file, and keeps the answer per file. The three shared files are
 * answered "trusted" over the backend's own route before the page loads,
 * which every project may do at once since none ever answers otherwise. The
 * asking itself is driven through the page, on the per-project file, which is
 * put back to "not asked" first so a retry starts where the first try did.
 */

const KANBAN_URL = "/kanban.html";
const IMAGE = "128x128.png";
const TEXT = "README.md";
const PDF = "twelve-pages.pdf";

/** Said where the board runs alone, with no file viewer to open in. */
const NOWHERE = "Open this card in the Hylla app to see its files.";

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
): Promise<{ path: string; state: string; folder: string }> {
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

/** What the backend says about a file, as the page reads it before opening. */
async function backendFacts(
  page: Page,
  attachmentId: string,
): Promise<{ status: number; state?: string }> {
  const res = await page.request.get(`${BACKEND_URL}/attachment_trust`, {
    params: { id: attachmentId },
  });
  const body = (await res.json()) as { state?: string };
  return { status: res.status(), state: body.state };
}

async function openPanel(page: Page, card: FreeCard) {
  await page.goto(KANBAN_URL);
  const button = await boardTile(page, card.id, { column: card.column });
  await expect(button).toBeVisible({ timeout: 30_000 });
  await button.click();
  const detail = page.getByTestId("kanban-card-detail");
  await expect(detail).toBeVisible();
  // A card opens on its comment or Details; its files are folded unless they
  // are all it holds (DL-613), and a person opens them by their fold.
  // Every card here has files, so the fold comes, in one state or the other.
  const fold = detail.getByRole("button", {
    name: /^(Show|Hide) linked files$/,
  });
  await expect(fold).toBeVisible();
  if ((await fold.getAttribute("aria-expanded")) !== "true") await fold.click();
  await expect(fold).toHaveAttribute("aria-expanded", "true");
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
  test("shows the card's files from their own bytes, and opens a trusted one with no viewer of the card's own", async ({
    page,
  }, testInfo) => {
    const project = testInfo.project.name;
    const errors = collectBrowserErrors(page);
    const card = await attachCard(page, project);
    expect(card.attachments.map((a) => a.file_name).sort()).toEqual(
      [IMAGE, TEXT, PDF].sort(),
    );

    const { button, detail } = await openPanel(page, card);
    // The board says the card carries files before it is opened: in its name,
    // and in its details once they are shown.
    await expect(button).toHaveAttribute("aria-label", /, 3 linked files/);

    const files = detail.getByRole("region", { name: "Linked files (3)" });
    await expect(files).toContainText("The board keeps no copy.");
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

    // Every kind opens the same way: no viewer, no PDF engine, no frame of
    // the card's own; this page says where the file opens instead. Judged in
    // light and dark, as the viewport projects run light only; the board
    // paints its scheme once, as it loads, so dark loads it again.
    for (const colorScheme of ["light", "dark"] as const) {
      if (colorScheme === "dark") {
        await page.emulateMedia({ colorScheme });
        await openPanel(page, card);
      }
      await expect(page.locator("html")).toHaveClass(
        new RegExp(`\\b${colorScheme}\\b`),
      );
      for (const name of [IMAGE, TEXT, PDF]) {
        const control = files.getByRole("button", {
          name: new RegExp(`^Open linked file ${name.replace(".", "\\.")}`),
        });
        await control.click();
        const open = page.getByTestId("card-file-open");
        await expect(open).toHaveAttribute("data-step", "nowhere");
        await expect(open.getByTestId("card-file-nowhere")).toHaveText(NOWHERE);
        await expect(page.locator("canvas, iframe, embed, object")).toHaveCount(
          0,
        );
        await expect(page.getByText("Back to card")).toHaveCount(0);
        const axe = await new AxeBuilder({ page })
          .include('[data-testid="card-file-open"]')
          .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
          .analyze();
        expect(
          axe.violations,
          `${colorScheme}: ${JSON.stringify(axe.violations, null, 2)}`,
        ).toEqual([]);
        if (name === IMAGE) {
          await page.screenshot({
            path: testInfo.outputPath(
              `board-attachments-file-${colorScheme}-${project}.png`,
            ),
          });
        }
        // Close returns to the card, focus on the file that asked.
        await open.getByRole("button", { name: "Close" }).click();
        await expect(open).toBeHidden();
        await expect(detail).toBeVisible();
        await expect(control).toBeFocused();
      }
    }
    await page.screenshot({
      path: testInfo.outputPath(`board-attachments-nowhere-${project}.png`),
    });

    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    expect(errors, errors.join("\n")).toHaveLength(0);
  });

  test("asks before it opens a file, keeps the answer, and reads nothing of the file until trusted", async ({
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
    // Back to "not asked", whatever an earlier try left: answer, then undo
    // the file's answer and its folder's.
    const { path, folder } = await answerTrust(
      page,
      attachment.attachment_id,
      "denied",
    );
    const undone = await page.request.post(`${BACKEND_URL}/file_trust_revoke`, {
      data: { path },
    });
    expect(await undone.json()).toBe(true);
    // In a folder of this project's own (`fixtures/ask-first/<project>`).
    expect(folder.endsWith(`/fixtures/ask-first/${project}`)).toBe(true);
    const unfolder = await page.request.post(`${BACKEND_URL}/trust_revoke`, {
      data: { path: folder },
    });
    expect(unfolder.ok(), `POST /trust_revoke → ${unfolder.status()}`).toBe(
      true,
    );
    expect(await backendFacts(page, attachment.attachment_id)).toEqual({
      status: 200,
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

    // The question, in a small window of its own, with what Hylla knows.
    const open = page.getByTestId("card-file-open");
    const prompt = open.getByTestId("file-trust-prompt");
    await expect(prompt).toBeVisible();
    await expect(open).toHaveAttribute("data-step", "ask");
    await expect(
      open.getByRole("heading", { name: "Trust this folder?" }),
    ).toBeVisible();
    await expect(prompt).toHaveAttribute("data-trust-state", "unknown");
    await expect(prompt.getByTestId("file-trust-path")).toHaveText(path);
    expect(path.endsWith(`/fixtures/ask-first/${project}/${file}`)).toBe(true);
    // What a yes covers: the file's folder, said in full (DL-428 items 1, 4).
    await expect(prompt.getByTestId("file-trust-folder")).toHaveText(folder);
    await expect(prompt.getByTestId("file-trust-inside")).toHaveText("No");
    const facts = prompt.getByTestId("file-trust-facts");
    await expect(facts).toContainText(file);
    await expect(facts).toContainText("PDF (application/pdf)");
    await expect(facts).toContainText("e2e-orchestrator");
    await expect(facts).toContainText(`the card “${card.title}”`);

    // Nothing of the file is on the page, and nothing read its bytes.
    await expect(open.locator("canvas, iframe, embed, object")).toHaveCount(0);
    const bytesRead = () =>
      requested.filter((u) =>
        u.includes(
          `/attachment?id=${encodeURIComponent(attachment.attachment_id)}`,
        ),
      );
    expect(bytesRead()).toEqual([]);

    // The safe answer holds focus; both answers and the explanation are
    // large enough to press.
    const deny = open.getByRole("button", { name: "Don't open" });
    const allow = open.getByRole("button", { name: "Trust folder and open" });
    const why = prompt.getByTestId("file-trust-why");
    await expect(deny).toBeFocused();
    const whyBar = why.locator("[data-fold-bar]");
    const whyPress = why.locator("[data-fold-press]");
    for (const target of [deny, allow, whyBar]) {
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
    const scan = () =>
      new AxeBuilder({ page })
        .include('[data-testid="card-file-open"]')
        .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
        .analyze();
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
      const title = open.getByRole("heading", { name: "Trust this folder?" });
      for (const part of [title, deny, allow]) {
        await expect(part).toBeInViewport({ ratio: 1 });
      }
      // Nothing runs off the side, in the window or in the part that scrolls.
      for (const box of [open, prompt]) {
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
    await expect(whyPress).toHaveAttribute("aria-expanded", "false");
    await whyPress.focus();
    await page.keyboard.press("Enter");
    await expect(whyPress).toHaveAttribute("aria-expanded", "true");
    await expect(why.locator("li").first()).toHaveText(
      "A file can carry code that attacks the program that opens it.",
    );
    await expect(why.locator("li").nth(1)).toHaveText(
      "Hylla opens it in its own file viewer, where every file opens.",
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
        const heading = el.querySelector<HTMLElement>("[data-fold-bar]");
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
    await expect(open).toBeHidden();
    await expect(chip).toBeFocused();
    expect((await backendFacts(page, attachment.attachment_id)).state).toBe(
      "unknown",
    );

    // "Don't open" is kept, on the backend, and the file says so calmly.
    await chip.click();
    await open.getByRole("button", { name: "Don't open" }).click();
    await expect(open).toBeHidden();
    await expect(chip).toBeFocused();
    expect((await backendFacts(page, attachment.attachment_id)).state).toBe(
      "denied",
    );
    await chip.click();
    const calm = open.getByTestId("file-trust-denied");
    await expect(calm).toContainText("You chose not to open this file.");
    await expect(open.getByTestId("file-trust-prompt")).toHaveCount(0);
    await expect(page.locator('[role="alert"]')).toHaveCount(0);
    axe = await scan();
    expect(axe.violations, JSON.stringify(axe.violations, null, 2)).toEqual([]);
    await page.screenshot({
      path: testInfo.outputPath(`trust-denied-${project}.png`),
    });

    // The way back: decide again, trust it, and it is told where it opens.
    await calm.getByRole("button", { name: "Decide again" }).click();
    await expect(open.getByTestId("file-trust-prompt")).toHaveAttribute(
      "data-trust-state",
      "denied",
    );
    await expect(
      open.getByRole("button", { name: "Don't open" }),
    ).toBeFocused();
    await open.getByRole("button", { name: "Trust folder and open" }).click();
    await expect(open.getByTestId("card-file-nowhere")).toHaveText(NOWHERE);
    expect((await backendFacts(page, attachment.attachment_id)).state).toBe(
      "trusted",
    );
    // The yes is the folder's: it is in Settings' trusted folders, and the
    // file's own "Don't open" is gone.
    const trusted = await page.request.post(`${BACKEND_URL}/trust_check`, {
      data: { path: folder },
    });
    expect(await trusted.json()).toMatchObject({ decision: "trusted" });
    await open.getByRole("button", { name: "Close" }).click();
    await expect(open).toBeHidden();

    // Trusted: the next open asks nothing.
    await chip.click();
    await expect(open.getByTestId("card-file-nowhere")).toBeVisible();
    await expect(open.getByTestId("file-trust-prompt")).toHaveCount(0);

    expect(errors, errors.join("\n")).toHaveLength(0);
  });
});

test("serves pdf.js its data files from the app, and no font file at all", async ({
  page,
}) => {
  const head = async (path: string) => {
    const res = await page.request.get(path);
    return {
      type: res.headers()["content-type"] ?? "",
      start: (await res.body()).subarray(0, 4).toString("latin1"),
    };
  };
  // A character map and the no-WebAssembly image decoder.
  expect((await head("/pdfjs/cmaps/UniJIS-UTF16-H.bcmap")).type).toBe(
    "application/octet-stream",
  );
  expect((await head("/pdfjs/wasm/openjpeg_nowasm_fallback.js")).type).toBe(
    "text/javascript",
  );
  // Hylla ships no font files (DL-729 item 1): a PDF that leaves a standard
  // font out is drawn with the device's own. pdf.js carries the Foxit Type 1
  // fonts and the GPL Liberation Sans; whatever answers at their paths must
  // be neither. A Type 1 font starts with 0x80 0x01, a TrueType one with
  // these four bytes.
  for (const font of [
    "/pdfjs/standard_fonts/FoxitSymbol.pfb",
    "/pdfjs/standard_fonts/FoxitDingbats.pfb",
    "/pdfjs/standard_fonts/FoxitSans.pfb",
    "/pdfjs/standard_fonts/LICENSE_FOXIT",
    "/pdfjs/standard_fonts/LiberationSans-Regular.ttf",
    "/pdfjs/standard_fonts/LiberationSans-Bold.ttf",
    "/pdfjs/standard_fonts/LICENSE_LIBERATION",
  ]) {
    const got = await head(font);
    expect(got.type, font).not.toMatch(/font|octet-stream/);
    expect(got.start.slice(0, 2), font).not.toBe("\x80\x01");
    expect(got.start, font).not.toBe("\x00\x01\x00\x00");
    expect(got.start, font).not.toBe("LICE");
  }
  // Nothing outside the declared folders is reachable through the route.
  const outside = await head("/pdfjs/wasm/..%2Fpackage.json");
  expect(outside.start).not.toBe('{\n  "');
});
