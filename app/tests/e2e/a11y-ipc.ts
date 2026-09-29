import type { Page } from "@playwright/test";

import { SHIPPED_DEFAULTS_ROUTES } from "./tauri-shell-bridge";

export const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

/** Every command a settings tab reads on the live backend. */
export const SETTINGS_ROUTES: Record<string, string> = {
  ...SHIPPED_DEFAULTS_ROUTES,
  hylla_harness_list: "GET /harness",
  hylla_prompt_list: "GET /prompt",
  hylla_model_settings_list: "GET /model_settings",
  hylla_provider_settings_list: "GET /provider_settings",
};

/**
 * Fixed answers for native commands no devserver route serves — the phone
 * link, the pairing offer, the lock — layered OVER whatever bridge the page
 * already installed. Anything not named here falls through to that bridge, so
 * a `hylla_*` command still reaches the live backend or rejects loudly.
 *
 * WHAT A SPEC USING THIS MAY CLAIM: how a surface RENDERS a given answer —
 * markup, names, contrast, focus, target size. Never how the native side
 * behaves; that is `src-tauri`'s own suite (HYLLA.md §9).
 *
 * An answer of `{ __reject: value }` rejects with that value, the way a Tauri
 * command's `Err` crosses the IPC boundary; `{ __pending: true }` never
 * answers, holding a screen on its waiting state.
 *
 * Must be installed AFTER the bridge: init scripts run in the order added.
 */
export async function answerCommands(
  page: Page,
  answers: Record<string, unknown>,
): Promise<void> {
  await page.addInitScript((table: Record<string, unknown>) => {
    const w = window as unknown as {
      __TAURI_INTERNALS__?: {
        invoke?: (cmd: string, args?: unknown) => Promise<unknown>;
      };
    };
    const internals = w.__TAURI_INTERNALS__;
    if (!internals?.invoke) {
      throw new Error("answerCommands: install a Tauri bridge first");
    }
    const inner = internals.invoke;
    internals.invoke = async (cmd: string, args?: unknown) => {
      if (!Object.hasOwn(table, cmd)) return inner(cmd, args);
      const answer = table[cmd];
      if (typeof answer === "object" && answer !== null) {
        if ("__reject" in answer) {
          throw structuredClone((answer as { __reject: unknown }).__reject);
        }
        if ("__pending" in answer) return new Promise(() => {});
      }
      // A copy per call, so a surface mutating its answer cannot change the next.
      return structuredClone(answer);
    };
  }, answers);
}

/**
 * The shared settings.db and every other spec's rows are live state, so a
 * surface waits until its own loading lines are gone before it is judged: a
 * scan of "Loading…" is a scan of nothing.
 */
export async function settled(page: Page): Promise<void> {
  await page.waitForLoadState("networkidle");
  await page.waitForFunction(
    () =>
      ![...document.querySelectorAll('[role="status"]')].some((el) =>
        /^Loading/.test((el.textContent ?? "").trim()),
      ),
    undefined,
    { timeout: 30_000 },
  );
  await page.evaluate(async () => {
    await document.fonts.ready;
  });
}
