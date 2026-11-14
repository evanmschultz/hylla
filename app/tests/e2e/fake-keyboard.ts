import type { Page, TestInfo } from "@playwright/test";
import { expect, test } from "./strict-page";

/**
 * The phone's on-screen keyboard, stood in for where no browser raises one.
 *
 * WHAT IT SHOWS: what the app does when the visual viewport shortens, which is
 * all WebKit on iOS tells a page when the keyboard opens. The layout viewport
 * keeps its height and only the visual one shrinks.
 *
 * WHAT IT CANNOT SHOW: the real keyboard's own height, its suggestion and form
 * bars, the page WebKit scrolls by itself to reach a field, the safe areas, or
 * whether a tap raises the keyboard at all. Those need a phone or a simulator.
 */

/** A visual viewport the spec can shorten; install before the app loads. */
export function fakeKeyboard(): void {
  const events = new EventTarget();
  let keyboard = 0;
  const vv = {
    get width() {
      return window.innerWidth;
    },
    get height() {
      return window.innerHeight - keyboard;
    },
    offsetTop: 0,
    offsetLeft: 0,
    pageTop: 0,
    pageLeft: 0,
    scale: 1,
    addEventListener: events.addEventListener.bind(events),
    removeEventListener: events.removeEventListener.bind(events),
  };
  Object.defineProperty(window, "visualViewport", {
    configurable: true,
    get: () => vv,
  });
  (window as unknown as { __keyboard: (px: number) => void }).__keyboard = (
    px,
  ) => {
    keyboard = px;
    events.dispatchEvent(new Event("resize"));
  };
}

/** Raises the stand-in keyboard to `px`, or puts it away at 0. */
export async function showKeyboard(page: Page, px: number): Promise<void> {
  await page.evaluate((h) => {
    (window as unknown as { __keyboard: (px: number) => void }).__keyboard(h);
  }, px);
  await expect(page.locator("html")).toHaveAttribute(
    "data-keyboard",
    px > 120 ? "open" : "closed",
  );
}

/**
 * Mounts the phone's keyboard handling on the board page exactly as the phone
 * entry does (`src/mobile/main.tsx`); Vite serves the modules as source. The
 * phone build's own page needs a paired desktop, so the board page stands in:
 * the card panel is the same component either way.
 */
export async function mountPhoneHandling(page: Page): Promise<void> {
  await page.addScriptTag({
    type: "module",
    content: [
      'import "/src/mobile/phoneInputs.css";',
      'import { trackVisualViewport } from "/src/mobile/viewport.ts";',
      "trackVisualViewport(document.documentElement);",
    ].join("\n"),
  });
  await framePhoneShell(page);
  await expect(page.locator("html")).toHaveAttribute("data-keyboard", "closed");
}

/**
 * The phone draws every screen inside its shell, pinned to the visual viewport
 * (`MobileShell.tsx`), and the board inside a box the shell's size whose
 * viewport-tall roots take that box's height instead (`FeatureSurface.tsx`).
 * The board page stands in for that screen, so it is framed the same way: the
 * keyboard shortens the board, and a card shown in its place, as it does on
 * the phone. Nothing outside the board page's root is touched.
 */
const PHONE_SHELL_CSS = `
#kanban-root {
  position: fixed;
  left: 0;
  right: 0;
  top: var(--vv-top, 0px);
  height: var(--vv-height, 100dvh);
  overflow: auto;
}
#kanban-root > main { height: 100%; }
#kanban-root .h-dvh { height: 100%; }
#kanban-root .min-h-dvh { min-height: 100%; }
`;

/** Frames the board page as the phone's shell frames its screen. */
export async function framePhoneShell(page: Page): Promise<void> {
  await page.addStyleTag({ content: PHONE_SHELL_CSS });
}

/** The phone's bar over the keyboard is judged at the phone and tablet sizes. */
export function phoneAndTabletOnly(info: TestInfo): void {
  test.skip(
    /1280x800/.test(info.project.name),
    "the phone bar is judged at the phone and tablet sizes",
  );
}

/** Adds the app's own bar over the keyboard to the page, as the phone's shell does. */
export async function addTheBar(page: Page): Promise<void> {
  await page.addScriptTag({
    type: "module",
    content:
      'import { mountKeyboardBar } from "/tests/e2e/mount/keyboardBar.tsx"; mountKeyboardBar();',
  });
  await expect(page.getByTestId("keyboard-bar-host")).toBeAttached();
}
