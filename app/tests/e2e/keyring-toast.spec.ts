import { expect, test } from "@playwright/test";
import { collectConsoleErrors } from "./console-collectors";
import {
  installTauriShellBridge,
  SHIPPED_DEFAULTS_ROUTES,
} from "./tauri-shell-bridge";

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

/** Makes `secrets_get_all` fail the way a locked keychain does. */
async function breakTheKeychain(
  page: import("@playwright/test").Page,
): Promise<void> {
  await page.addInitScript(() => {
    const w = window as unknown as {
      __TAURI_INTERNALS__: { invoke: (c: string, a: unknown) => unknown };
    };
    const inner = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = (cmd: string, args: unknown) => {
      if (cmd === "secrets_get_all" || cmd === "secrets_get")
        return Promise.reject(new Error("User interaction is not allowed."));
      return inner(cmd, args);
    };
  });
}

/**
 * The welcome screen is the first thing a new user sees, so a toast there is a
 * claim that something went wrong and must only appear when something did.
 *
 * A browser has no keychain. "No key saved" is the true answer there, not "it
 * could not be read" — and RULE ZERO makes a seven-line error over the first
 * screen an accessibility failure, not a cosmetic one.
 */
/** Anything a keyring failure would put on the console, however it is spelled. */
const KEYRING_NOISE = /saved api key|keychain|Keyring\w*Error/i;

/**
 * A toast owed to this load is raised by the same bootstrap effect that the
 * failure case below is raised by, and that case has it up well inside the
 * default expect timeout. So the quiet is asserted at that same moment, and
 * then re-asserted after this bound: a toast that arrives later would still be
 * a defect, but no run-time bound can prove its absence forever.
 */
const SETTLE_MS = 2_000;

async function welcomeIsQuiet(
  page: import("@playwright/test").Page,
  testInfo: import("@playwright/test").TestInfo,
  label: string,
  consoleErrors: string[],
): Promise<void> {
  await expect(
    page.getByRole("heading", { name: "Hylla", level: 1 }),
  ).toBeVisible();
  const toasts = page.locator("[data-sonner-toast]");
  await expect(toasts).toHaveCount(0);
  await page.waitForTimeout(SETTLE_MS);

  const file = testInfo.outputPath(`${label}.png`);
  await page.screenshot({ path: file });
  await testInfo.attach(label, { path: file, contentType: "image/png" });

  const texts = await toasts.allInnerTexts();
  const noisy = consoleErrors.filter((t) => KEYRING_NOISE.test(t));
  console.log(
    `[${label} ${testInfo.project.name}] toasts=${JSON.stringify(texts)} ` +
      `console=${JSON.stringify(consoleErrors)}`,
  );

  expect(texts.join("\n")).not.toContain("Saved API keys");
  // The console half is an assertion, not a log line: a swallowed rejection
  // that never reaches a toast is still the app failing a read it cannot do.
  expect(noisy).toEqual([]);
}

test.describe("the keychain speaks only when it fails", () => {
  /**
   * THIS TIER CANNOT SEE THE BROWSER GUARD, and pretending otherwise would be
   * the misreport. `keychainHost()` is false only where `__TAURI_INTERNALS__`
   * is absent — and with it absent the app does not mount at all: `FileExplorer`,
   * `AgentNotificationsBridge` and `App` call `getCurrentWindow()`/
   * `getCurrentWebview()` unguarded and throw before any heading renders. A
   * bridge-less page therefore has no welcome screen to assert quiet.
   *
   * `keyring.test.ts` owns that guard ("reads absent, never failed, where there
   * is no keychain host"), and it goes red when the guard is removed. What this
   * tier owns is what only a browser can show: the rendered toast, its length,
   * and that a second mount does not stack a second one.
   */

  /** With the bridge, the host answers every slot absent — the harness's half. */
  test("a bridged welcome screen carries no keyring toast", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectConsoleErrors(page);
    await installTauriShellBridge(page, BACKEND, {});
    await page.goto("/", { waitUntil: "load" });
    await welcomeIsQuiet(page, testInfo, "welcome-clean", consoleErrors);
  });

  test("a real keychain failure still surfaces, short and once", async ({
    page,
  }, testInfo) => {
    await installTauriShellBridge(page, BACKEND, {});
    await breakTheKeychain(page);
    await page.goto("/", { waitUntil: "load" });

    const toast = page.locator("[data-sonner-toast]");
    await expect(toast).toHaveCount(1); // React double-mount collapses on the id
    await expect(toast).toContainText("Saved API keys could not be read");

    const file = testInfo.outputPath("welcome-keychain-failed.png");
    await page.screenshot({ path: file });
    await testInfo.attach("welcome-keychain-failed", {
      path: file,
      contentType: "image/png",
    });

    const body = (await toast.innerText()).trim();
    console.log(
      `[keyring-failed ${testInfo.project.name}] ${JSON.stringify(body)}`,
    );

    // SHORT: the visible body says what and what to do, and nothing else.
    expect(body.split("\n").filter((l) => l.trim()).length).toBeLessThanOrEqual(
      3,
    );
    // The internals are not shouted at someone who cannot act on them.
    expect(body).not.toContain("api-key");
    expect(body).not.toContain("keychain service");

    // DETAIL ON REQUEST, not detail by default.
    await toast.getByRole("button", { name: "Details" }).click();
    await expect(
      page
        .locator("[data-sonner-toast]")
        .filter({ hasText: "User interaction is not allowed." }),
    ).toHaveCount(1);
  });

  /** Settings must not show "no key saved" for keys it could not read. */
  test("Settings says the keys could not be read, and offers a retry", async ({
    page,
  }, testInfo) => {
    await installTauriShellBridge(page, BACKEND, SHIPPED_DEFAULTS_ROUTES);
    await breakTheKeychain(page);
    await page.goto("/settings.html?tab=models", { waitUntil: "load" });

    const alert = page
      .getByRole("alert")
      .filter({ hasText: "Saved API keys could not be read" });
    await expect(alert).toBeVisible({ timeout: 30_000 });
    await expect(alert).toHaveAttribute("data-tone", "error");
    const retry = alert.getByRole("button", { name: "Try again" });
    await expect(retry).toBeVisible();
    await expect(page.getByText("Loading…")).toHaveCount(0);

    const file = testInfo.outputPath(
      `settings-keys-unreadable-${testInfo.project.name}.png`,
    );
    await page.screenshot({ path: file });
    await testInfo.attach("settings-keys-unreadable", {
      path: file,
      contentType: "image/png",
    });

    await retry.focus();
    await expect(retry).toBeFocused();
    await page.keyboard.press("Enter");
    // Still failing, so still said — not a blank or a spinner.
    await expect(alert).toBeVisible();
  });
});
