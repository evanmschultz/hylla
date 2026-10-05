import { expect, type Page, type TestInfo, test } from "@playwright/test";
import { picture } from "./picture";
import { expectInsidePadding, insetsWithin } from "./steady";
import { installTauriStub } from "./tauri-stub";

/**
 * THE STRIP UNDER THE TERMINAL, in a real browser: no button it holds is drawn
 * to its edge, every one is the one touch size, and who holds the terminal is
 * a word that shows. At 100%, 150% and 155%, upright and sideways, on a
 * phone's screen and a tablet's.
 *
 * The phone build's own page needs a paired desktop, so this mounts the real
 * strip with the terminal's real buttons in it (`mount/terminalOwner.tsx`) on
 * a page Vite serves. How it sits under a live terminal is seen on the
 * simulator.
 */

/** Screens in points: an iPhone 17 Pro and an 11-inch iPad. */
const SCREENS = {
  phone: { width: 402, height: 874 },
  tablet: { width: 834, height: 1210 },
} as const;

/** The least room between a drawn button and the strip's edge, CSS px. */
const LEAST_PADDING = 4;

const BUTTONS = [
  "terminal-keys-open",
  "terminal-compose-open",
  "terminal-keyboard-toggle",
  "status-more",
] as const;

function oneProjectPerEngine(info: TestInfo): void {
  test.skip(
    !["desktop-1280x800", "webkit-1280x800"].includes(info.project.name),
    "each case sets its own viewport; one project per engine covers them",
  );
}

async function strip(
  page: Page,
  screen: { width: number; height: number },
  zoom: number,
  options: {
    name?: string;
    saveDirty?: boolean;
    ownStrip?: boolean;
    phone?: boolean;
    bare?: boolean;
  } = {},
): Promise<void> {
  await installTauriStub(page);
  // The phone lays its page out 1/zoom as wide and scales it up.
  await page.setViewportSize({
    width: Math.round(screen.width / zoom),
    height: Math.round(screen.height / zoom),
  });
  await page.goto("/kanban.html", { waitUntil: "load" });
  await page.evaluate((z) => {
    document.documentElement.style.setProperty("--app-zoom", String(z));
  }, zoom);
  await page.addScriptTag({
    type: "module",
    content: `import { mountTerminalOwner } from "/tests/e2e/mount/terminalOwner.tsx"; mountTerminalOwner(${JSON.stringify(options)});`,
  });
  if (options.bare === true) {
    await expect(page.getByTestId("owner-strip")).toBeAttached({
      timeout: 30_000,
    });
    await page.evaluate(() => document.fonts.ready);
    return;
  }
  await expect(page.getByTestId("terminal-keys-open")).toBeVisible({
    timeout: 30_000,
  });
  // Who holds the terminal is said in the status strip, where there is one.
  if (options.ownStrip !== true)
    await expect(page.getByTestId("terminal-owner-dot")).toBeVisible();
  await page.evaluate(() => document.fonts.ready);
}

/** The one touch size as the page resolves it, CSS px. */
function touchTarget(page: Page): Promise<number> {
  return page.evaluate(() => {
    const probe = document.createElement("div");
    probe.style.height = "var(--touch-target)";
    document.body.append(probe);
    const px = probe.getBoundingClientRect().height;
    probe.remove();
    return px;
  });
}

for (const [device, screen] of Object.entries(SCREENS)) {
  for (const turned of [false, true]) {
    for (const zoom of [1, 1.5, 1.55]) {
      const way = turned ? "sideways" : "upright";
      const size = turned
        ? { width: screen.height, height: screen.width }
        : screen;
      test(`${device} ${way} at ${zoom * 100}%: no strip button reaches the strip's edge`, async ({
        page,
      }, info) => {
        oneProjectPerEngine(info);
        test.setTimeout(90_000);
        await strip(page, size, zoom);

        const target = await touchTarget(page);
        // 44 pt on the glass, never under two rem of the page's own text.
        expect(target).toBeCloseTo(Math.max(32, 44 / zoom), 1);

        for (const button of BUTTONS) {
          await expectInsidePadding(
            page,
            button,
            "phone-status-strip",
            ["top", "bottom", "right"],
            LEAST_PADDING,
          );
          const box = await page.getByTestId(button).boundingBox();
          expect(box?.height, `${button} height`).toBeCloseTo(target, 1);
          expect(box?.width ?? 0, `${button} width`).toBeGreaterThanOrEqual(
            target - 0.5,
          );
        }
        // The strip is as tall as a button and its padding, and no taller.
        const { padding } = await insetsWithin(
          page,
          "terminal-keys-open",
          "phone-status-strip",
        );
        const stripBox = await page
          .getByTestId("phone-status-strip")
          .boundingBox();
        expect(stripBox?.height).toBeCloseTo(
          target + padding.top + padding.bottom + 1,
          0,
        );
        await page.screenshot({
          path: info.outputPath(
            `strip-${device}-${way}-${zoom}-${info.project.name}.png`,
          ),
        });
      });
    }
  }
}

/**
 * DL-521 item 1: on the phone the strip under the terminal draws no path. The
 * header names the terminal; a path squeezed beside Keys and Compose was cut
 * to a few letters and said nothing new.
 */
for (const zoom of [1, 1.55]) {
  test(`the phone's strip at ${zoom * 100}% draws no path, and every button is whole`, async ({
    page,
  }, info) => {
    oneProjectPerEngine(info);
    await strip(page, SCREENS.phone, zoom, { phone: true });
    const bar = page.getByTestId("phone-status-strip");
    await expect(
      bar.getByRole("navigation", { name: "breadcrumb" }),
    ).toHaveCount(0);
    await expect(bar).not.toContainText("desktop 6");
    const target = await touchTarget(page);
    for (const button of BUTTONS.filter((b) => b !== "status-more")) {
      const box = await page.getByTestId(button).boundingBox();
      expect(box?.height, `${button} height`).toBeCloseTo(target, 1);
      const cut = await page
        .getByTestId(button)
        .evaluate((el) => el.scrollWidth > el.clientWidth + 1);
      expect(cut, `${button} cut`).toBe(false);
    }
    await expect(page.getByTestId("terminal-owner-word")).toHaveText("Yours");

    // Keys and Compose behave alike: one font, and both words or both marks,
    // whichever this width takes; every mark on the strip one size.
    const faces = await page.evaluate(() =>
      ["terminal-keys-open", "terminal-compose-open"].map((id) => {
        const b = document.querySelector(`[data-testid="${id}"]`) as Element;
        const shown = (sel: string) => {
          const el = b.querySelector(sel);
          return el !== null && el.getBoundingClientRect().width > 1;
        };
        return {
          font: getComputedStyle(b).fontFamily,
          word: shown("[data-strip-word]"),
          mark: shown("[data-strip-mark]"),
        };
      }),
    );
    expect(faces[0]).toEqual(faces[1]);
    expect(
      faces[0].word !== faces[0].mark,
      "a word or a mark, never both",
    ).toBe(true);
    // The narrow strip takes marks; at 100% there is room for the words.
    expect(faces[0].mark).toBe(zoom > 1);
    const marks = await bar.evaluate((el) =>
      [...el.querySelectorAll("button svg")]
        .filter((s) => s.getBoundingClientRect().width > 1)
        .map((s) => Math.round(s.getBoundingClientRect().width)),
    );
    expect(new Set(marks).size, `mark sizes ${marks}`).toBe(1);
    // Status is a word in the header's More on the phone, never a mark here.
    await expect(page.getByTestId("status-more")).toHaveCount(0);
    await picture(page, info, `strip-phone-no-path-${zoom}`);
  });
}

/**
 * A screen that puts nothing in the phone's strip, as the board, the graph
 * and a PDF do: the strip gives its row back instead of standing empty above
 * the tab bar. A narrow desktop window keeps its strip, which holds its path
 * and its Status.
 */
test("the phone's strip with nothing in it takes no row", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  await strip(page, SCREENS.phone, 1, { phone: true, bare: true });
  const bar = page.getByTestId("phone-status-strip");
  await expect(bar).toBeAttached();
  await expect(bar).toBeHidden();
  await picture(page, info, "strip-phone-bare");
});

test("a narrow desktop window's strip with no terminal keeps its path and Status", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  await strip(page, SCREENS.phone, 1, { bare: true });
  await expect(page.getByTestId("phone-status-strip")).toBeVisible();
  await expect(page.getByTestId("status-more")).toBeVisible();
});

test("an editor's Save sits inside the strip's padding too", async ({
  page,
}, info) => {
  oneProjectPerEngine(info);
  await strip(page, SCREENS.phone, 1.5, { saveDirty: true });
  await expectInsidePadding(
    page,
    "status-save",
    "phone-status-strip",
    ["top", "bottom"],
    LEAST_PADDING,
  );
});

/**
 * A terminal with no status strip under it gives its two buttons a strip of
 * their own (`TerminalKeyBar`). The same rule holds there: no button is drawn
 * to the strip's edge.
 */
for (const zoom of [1, 1.5]) {
  test(`the terminal's own strip at ${zoom * 100}%: no button reaches its edge`, async ({
    page,
  }, info) => {
    oneProjectPerEngine(info);
    await strip(page, SCREENS.phone, zoom, { ownStrip: true });
    await expect(page.getByTestId("phone-status-strip")).toHaveCount(0);
    for (const button of [
      "terminal-keys-open",
      "terminal-compose-open",
      "terminal-keyboard-toggle",
    ]) {
      await expectInsidePadding(
        page,
        button,
        "terminal-keys-strip",
        ["top", "bottom", "right"],
        LEAST_PADDING,
      );
    }
    await page.screenshot({
      path: info.outputPath(`own-strip-${zoom}-${info.project.name}.png`),
    });
  });
}

/**
 * Sideways with the keyboard up the strip gives its row back to the terminal
 * and its two buttons float over the terminal's corner (`phoneInputs.css`).
 * Floating, they still keep off the screen's edge.
 */
for (const zoom of [1, 1.5]) {
  test(`sideways with the keyboard up at ${zoom * 100}%: the floating buttons keep a margin from the edge`, async ({
    page,
  }, info) => {
    oneProjectPerEngine(info);
    await strip(
      page,
      { width: SCREENS.phone.height, height: SCREENS.phone.width },
      zoom,
    );
    await page.evaluate(() => {
      document.documentElement.dataset.keyboard = "open";
    });
    const floating = page.getByTestId("phone-status-strip");
    await expect(floating).toHaveCSS("position", "absolute");
    await expect(page.getByTestId("status-more")).toBeHidden();
    for (const button of [
      "terminal-keys-open",
      "terminal-compose-open",
      "terminal-keyboard-toggle",
    ]) {
      const { gap } = await insetsWithin(page, button, "owner-host");
      expect(gap.right, `${button} right`).toBeGreaterThanOrEqual(
        LEAST_PADDING - 0.5,
      );
      expect(gap.bottom, `${button} bottom`).toBeGreaterThanOrEqual(
        LEAST_PADDING - 0.5,
      );
    }
    await page.screenshot({
      path: info.outputPath(`strip-floating-${zoom}-${info.project.name}.png`),
    });
  });
}

/**
 * Who holds the terminal is said in a word, never a dot alone. On a strip too
 * narrow for the terminal's name and the word side by side, the word goes
 * under the name: it is drawn, whole, inside the strip.
 */
for (const zoom of [1, 1.55]) {
  test(`"Yours" is drawn whole on a strip with a long name at ${zoom * 100}%`, async ({
    page,
  }, info) => {
    oneProjectPerEngine(info);
    const NAME = "a-terminal-with-a-very-long-name-indeed";
    await strip(page, SCREENS.phone, zoom, { name: NAME });
    const word = page.getByTestId("terminal-owner-word");
    await expect(word).toHaveText("Yours");
    const seen = await word.evaluate((el) => {
      const box = el.getBoundingClientRect();
      // Every ancestor that clips, up to the strip: the word's box must lie
      // inside each, or part of it is cut off.
      const cut: string[] = [];
      for (
        let at = el.parentElement;
        at !== null && at.getAttribute("data-testid") !== "owner-strip";
        at = at.parentElement
      ) {
        if (getComputedStyle(at).overflow === "visible") continue;
        const clip = at.getBoundingClientRect();
        if (
          box.left < clip.left - 0.5 ||
          box.right > clip.right + 0.5 ||
          box.top < clip.top - 0.5 ||
          box.bottom > clip.bottom + 0.5
        )
          cut.push(at.className);
      }
      // What is on top at the word's middle: the word itself, not a cover.
      const top = document.elementFromPoint(
        box.left + box.width / 2,
        box.top + box.height / 2,
      );
      return {
        width: box.width,
        height: box.height,
        cut,
        onTop: top === el || el.contains(top) || (top?.contains(el) ?? false),
      };
    });
    expect(seen.cut, "ancestors that cut the word").toEqual([]);
    expect(seen.width).toBeGreaterThan(20);
    expect(seen.height).toBeGreaterThan(8);
    expect(seen.onTop).toBe(true);

    // The word does not buy its place with the name's: on a strip too narrow
    // for both in a row, the word is under the name, which keeps the row.
    const nameBox = await page
      .getByTestId("phone-status-strip")
      .getByText(NAME)
      .boundingBox();
    const wordBox = await word.boundingBox();
    const stripBox = await page.getByTestId("phone-status-strip").boundingBox();
    if (nameBox === null || wordBox === null || stripBox === null)
      throw new Error("the strip's name or word is not laid out");
    const narrow = stripBox.width < 22 * 16;
    expect(narrow, "which layout this size takes").toBe(zoom > 1);
    if (narrow) {
      expect(wordBox.y, "the word is under the name").toBeGreaterThanOrEqual(
        nameBox.y + nameBox.height - 1,
      );
    } else {
      expect(wordBox.x, "the word is beside the name").toBeGreaterThanOrEqual(
        nameBox.x + nameBox.width - 1,
      );
    }
    await page.screenshot({
      path: info.outputPath(`strip-yours-${zoom}-${info.project.name}.png`),
    });
  });
}
