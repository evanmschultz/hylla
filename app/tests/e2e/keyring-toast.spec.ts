import { expect, test } from "@playwright/test";
import { collectConsoleErrors } from "./console-collectors";
import {
  installTauriShellBridge,
  SHIPPED_DEFAULTS_ROUTES,
} from "./tauri-shell-bridge";

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

/**
 * Makes every `secrets_*` call fail the way a locked keychain does, and records
 * each one, so a spec can prove the app never asked.
 */
async function breakTheKeychain(
  page: import("@playwright/test").Page,
): Promise<void> {
  await page.addInitScript(() => {
    const w = window as unknown as {
      __TAURI_INTERNALS__: { invoke: (c: string, a: unknown) => unknown };
      __e2eSecretCalls?: string[];
    };
    const calls: string[] = [];
    w.__e2eSecretCalls = calls;
    const inner = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = (cmd: string, args: unknown) => {
      if (cmd.startsWith("secrets_")) {
        calls.push(cmd);
        return Promise.reject(new Error("User interaction is not allowed."));
      }
      return inner(cmd, args);
    };
  });
}

async function secretCalls(
  page: import("@playwright/test").Page,
): Promise<string[]> {
  return page.evaluate(
    () =>
      (window as unknown as { __e2eSecretCalls?: string[] }).__e2eSecretCalls ??
      [],
  );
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

  /**
   * The keychain holds only the in-app AI chat's provider keys, and no build
   * ships that chat. So even a keychain that would fail is never asked, and the
   * failure has nothing to say. `keyring.test.ts` keeps the failure wording
   * covered for the build that turns the chat back on.
   */
  test("a broken keychain is never asked, so the welcome stays quiet", async ({
    page,
  }, testInfo) => {
    const consoleErrors = collectConsoleErrors(page);
    await installTauriShellBridge(page, BACKEND, {});
    await breakTheKeychain(page);
    await page.goto("/", { waitUntil: "load" });
    await welcomeIsQuiet(
      page,
      testInfo,
      "welcome-keychain-unasked",
      consoleErrors,
    );
    expect(await secretCalls(page)).toEqual([]);
  });

  test("Settings Models shows Hylla's own models and no key rows", async ({
    page,
  }, testInfo) => {
    await installTauriShellBridge(page, BACKEND, {
      ...SHIPPED_DEFAULTS_ROUTES,
      hylla_model_settings_list: "GET /model_settings",
      hylla_concept_analogy_policy_get: "GET /concept_analogy_policy",
      hylla_provider_settings_list: "GET /provider_settings",
    });
    await breakTheKeychain(page);
    await page.goto("/settings.html?tab=models", { waitUntil: "load" });

    await expect(
      page.getByRole("heading", { name: "Models", exact: true }),
    ).toBeVisible({ timeout: 30_000 });
    await expect(
      page.getByText("Models for embeddings and algorithms."),
    ).toBeVisible();
    await expect(page.getByText("Providers", { exact: true })).toHaveCount(0);
    await expect(page.getByText(/saved api key/i)).toHaveCount(0);
    await expect(page.getByRole("tab", { name: "Agents" })).toHaveCount(0);
    // Control: both of Hylla's own panels loaded from the real backend, so the
    // page shown is the one a user sees, not two error cards.
    await expect(page.getByText("Add a model", { exact: true })).toBeVisible();
    await expect(page.locator('[data-tone="error"]')).toHaveCount(0);

    const file = testInfo.outputPath(
      `settings-models-no-chat-${testInfo.project.name}.png`,
    );
    await page.screenshot({ path: file, fullPage: true });
    await testInfo.attach("settings-models-no-chat", {
      path: file,
      contentType: "image/png",
    });
    expect(await secretCalls(page)).toEqual([]);
  });
});
