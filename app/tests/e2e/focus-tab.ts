import type { Browser, Locator, Page } from "@playwright/test";

export function focusKey(tabReachesButton: boolean, back = false): string {
  const key = back ? "Shift+Tab" : "Tab";
  return tabReachesButton ? key : `Alt+${key}`;
}

// On macOS WebKit, ordinary Tab can skip native buttons and links depending
// on the Mac's keyboard settings. Option+Tab includes them in that mode
// (Playwright page-focus.spec.ts, FO-006). Probe once per worker on a blank
// page, never on the control under test: a missing tab stop must still fail.
let tabReachesButton: Promise<boolean> | undefined;

async function probe(browser: Browser): Promise<boolean> {
  const page = await browser.newPage();
  try {
    await page.setContent("<input><button>Next</button><input>");
    await page.locator("input").first().focus();
    await page.keyboard.press("Tab");
    const reached = await page.evaluate(() => document.activeElement?.tagName);
    if (reached !== "BUTTON" && reached !== "INPUT") {
      throw new Error(`WebKit Tab probe landed on ${reached}`);
    }
    const full = reached === "BUTTON";
    console.log(
      `[focus] WebKit Tab reached ${reached}; using ${focusKey(full)}`,
    );
    return full;
  } finally {
    await page.close();
  }
}

export async function pressTab(
  target: Page | Locator,
  back = false,
): Promise<void> {
  const page = "keyboard" in target ? target : target.page();
  const browser = page.context().browser();
  let full = true;
  if (
    process.platform === "darwin" &&
    browser?.browserType().name() === "webkit"
  ) {
    tabReachesButton ??= probe(browser);
    full = await tabReachesButton;
  }
  const key = focusKey(full, back);
  if ("keyboard" in target) await target.keyboard.press(key);
  else await target.press(key);
}
