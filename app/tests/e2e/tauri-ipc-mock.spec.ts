import type { Page } from "@playwright/test";
import { collectConsoleErrors } from "./console-collectors";
import { expect, test } from "./strict-page";
import { installSettingsIpc } from "./tauri-ipc-mock";

/**
 * The IPC mock's own contract, which every settings spec leans on: a declared
 * answer comes back as declared, and a command no spec names fails loudly, by
 * name. If the loud default went quiet, a settings row sending a new command
 * would pass on an answer no desktop gives.
 *
 * The host page is fulfilled by the test itself, so this spec needs neither
 * Vite nor the devserver to answer, and no app code runs beside the mock.
 */

const HOST = "/e2e-ipc-mock-host.html";
const UNMOCKED = "no_such_command_xyz";
const UNMOCKED_LOG = `e2e IPC mock: unmocked command ${UNMOCKED}`;

type Outcome = { ok: unknown } | { err: unknown };

async function openHost(page: Page): Promise<void> {
  await page.route(`**${HOST}`, (route) =>
    route.fulfill({
      contentType: "text/html",
      body: '<!doctype html><html lang="en"><head><title>IPC mock host</title><link rel="icon" href="data:," /></head><body></body></html>',
    }),
  );
  await page.goto(HOST);
}

/** Calls `invoke` in the page and reports how it settled. */
async function invoke(page: Page, cmd: string): Promise<Outcome> {
  return page.evaluate(async (cmd) => {
    const w = window as unknown as {
      __TAURI_INTERNALS__: { invoke(cmd: string): Promise<unknown> };
    };
    try {
      return { ok: await w.__TAURI_INTERNALS__.invoke(cmd) };
    } catch (err) {
      return { err };
    }
  }, cmd);
}

test("an unmocked command rejects by name and logs a console error", async ({
  page,
  browserErrors,
}) => {
  // Anchored: only this exact line passes strict-page; any other error fails.
  browserErrors.expect(new RegExp(`^${UNMOCKED_LOG}$`));
  // The shared collector, so the positive controls in console-errors.spec.ts
  // range this listener too; attached before navigation so no line is missed.
  const logged = collectConsoleErrors(page);
  await installSettingsIpc(page, { answers: {} });
  await openHost(page);

  expect(await invoke(page, UNMOCKED)).toEqual({
    err: `unmocked command ${UNMOCKED}`,
  });
  // Logged as well as rejected, so a page that swallows the rejection still
  // shows the command by name.
  await expect.poll(() => logged).toEqual([UNMOCKED_LOG]);
});

test("a declared value answers, a fresh copy each call", async ({ page }) => {
  await installSettingsIpc(page, {
    answers: { e2e_value: { value: { rows: [1, 2] } } },
  });
  await openHost(page);

  expect(await invoke(page, "e2e_value")).toEqual({ ok: { rows: [1, 2] } });
  const fresh = await page.evaluate(async () => {
    const w = window as unknown as {
      __TAURI_INTERNALS__: { invoke(cmd: string): Promise<unknown> };
    };
    const first = await w.__TAURI_INTERNALS__.invoke("e2e_value");
    const second = await w.__TAURI_INTERNALS__.invoke("e2e_value");
    return first !== second;
  });
  expect(fresh).toBe(true);
});

test("a declared reject rejects with that value", async ({ page }) => {
  await installSettingsIpc(page, {
    answers: { e2e_reject: { reject: "permission denied" } },
  });
  await openHost(page);

  expect(await invoke(page, "e2e_reject")).toEqual({
    err: "permission denied",
  });
});
