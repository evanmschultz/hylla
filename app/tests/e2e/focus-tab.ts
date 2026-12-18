import type { Browser, Locator, Page } from "@playwright/test";

export async function focusKey(
  platform: string,
  engine: string | undefined,
  reachesButton: () => Promise<boolean>,
  back = false,
): Promise<string> {
  const key = back ? "Shift+Tab" : "Tab";
  if (platform !== "darwin" || engine !== "webkit") return key;
  return (await reachesButton()) ? key : `Alt+${key}`;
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
      `[focus] WebKit Tab reached ${reached}; using ${full ? "Tab" : "Alt+Tab"}`,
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
  const key = await focusKey(
    process.platform,
    browser?.browserType().name(),
    () => {
      if (!browser) throw new Error("WebKit Tab probe needs a browser");
      tabReachesButton ??= probe(browser);
      return tabReachesButton;
    },
    back,
  );
  if ("keyboard" in target) await target.keyboard.press(key);
  else await target.press(key);
}
