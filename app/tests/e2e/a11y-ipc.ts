import type { Page } from "@playwright/test";
import { SHIPPED_DEFAULTS_ROUTES } from "./tauri-shell-bridge";

export const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

/** Every command a settings tab reads on the live backend. */
export const SETTINGS_ROUTES: Record<string, string> = {
  ...SHIPPED_DEFAULTS_ROUTES,
  hylla_harness_list: "GET /harness",
  hylla_prompt_list: "GET /prompt",
  hylla_model_settings_list: "GET /model_settings",
  hylla_concept_analogy_policy_get: "GET /concept_analogy_policy",
  hylla_provider_settings_list: "GET /provider_settings",
  hylla_board_columns: "GET /board_columns",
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
 * answers, holding a screen on its waiting state;
 * `{ __byArg: field, values, otherwise }` answers `values[args[field]]`, or
 * `otherwise` for a value it does not name, as a store read by key does; the
 * value it picks may itself be `{ __pending: true }`, so one of many is held.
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
        if ("__byArg" in answer) {
          const by = answer as {
            __byArg: string;
            values: Record<string, unknown>;
            otherwise: unknown;
          };
          const at = String(
            (args as Record<string, unknown> | undefined)?.[by.__byArg],
          );
          const picked = Object.hasOwn(by.values, at)
            ? by.values[at]
            : by.otherwise;
          if (
            typeof picked === "object" &&
            picked !== null &&
            "__pending" in picked
          ) {
            return new Promise(() => {});
          }
          return structuredClone(picked);
        }
      }
      // A copy per call, so a surface mutating its answer cannot change the next.
      return structuredClone(answer);
    };
  }, answers);
}

/**
 * Answers one command from a live devserver GET whose body wraps the command's
 * return value in `field`, failing the way the command fails. The shell
 * bridge's route table returns a body whole, so a wrapped one needs this.
 * Must be installed AFTER the bridge, like {@link answerCommands}.
 */
export async function answerFromRoute(
  page: Page,
  cmd: string,
  path: string,
  field: string,
): Promise<void> {
  await page.addInitScript(
    ({ base, cmd, path, field }) => {
      const internals = (
        window as unknown as {
          __TAURI_INTERNALS__?: {
            invoke?: (cmd: string, args?: unknown) => Promise<unknown>;
          };
        }
      ).__TAURI_INTERNALS__;
      if (!internals?.invoke) {
        throw new Error("answerFromRoute: install a Tauri bridge first");
      }
      const inner = internals.invoke;
      internals.invoke = async (called: string, args?: unknown) => {
        if (called !== cmd) return inner(called, args);
        const res = await fetch(`http://${base}${path}`);
        if (!res.ok) throw `${res.status} ${await res.text()}`;
        const body = (await res.json()) as Record<string, unknown>;
        if (!Object.hasOwn(body, field)) {
          throw `${path} answered without "${field}"`;
        }
        return body[field];
      };
    },
    { base: BACKEND, cmd, path, field },
  );
}

/**
 * `pty_sessions` as the desktop answers it with three terminals: two running
 * in one folder, so their names take numbers, and one the person named whose
 * shell has ended. Every row shape the Terminal sessions tab draws is drawn,
 * and judged. The service's sessions have no devserver route: they are the
 * desktop's native side.
 */
export function terminalSessions(now: number): unknown[] {
  const row = (id: number, over: Record<string, unknown>) => ({
    id,
    shellPid: 40_000 + id,
    name: null,
    command: "zsh",
    folder: "/Users/someone/code/hylla",
    startedMs: now - 2 * 3_600_000,
    outputMs: now - 40_000,
    ended: null,
    service: "/Users/someone/Library/Application Support/app.hylla/sessions",
    ...over,
  });
  return [
    row(1, {}),
    row(2, { command: "claude" }),
    row(3, {
      name: "Release build",
      command: null,
      folder: null,
      ended: 1,
    }),
  ];
}

/** General's attachment-limit row, read from the live settings.db. */
export async function answerAttachmentLimits(page: Page): Promise<void> {
  await answerFromRoute(
    page,
    "hylla_attachment_limits_get",
    "/attachment_limits",
    "limits",
  );
}

/** Board's sessions-listed-for row, read from the live settings.db. */
export async function answerBoardSessions(page: Page): Promise<void> {
  await answerFromRoute(
    page,
    "hylla_board_sessions_get",
    "/board_sessions",
    "sessions",
  );
}

/**
 * Board's delivery row, read from the live settings.db. The route wraps the
 * declaration in `settings`; the command returns it bare.
 */
export async function answerBoardDeliverySettings(page: Page): Promise<void> {
  await answerFromRoute(
    page,
    "hylla_board_delivery_settings_get",
    "/board_delivery_settings",
    "settings",
  );
}

/** General's search-by-meaning rows, read from the live settings.db. */
export async function answerBoardSearchSettings(page: Page): Promise<void> {
  await answerFromRoute(
    page,
    "hylla_board_search_settings_get",
    "/board_search_settings",
    "settings",
  );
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
  await transitionsDone(page);
}

/**
 * A surface is judged at rest, not part-way through a transition: the tab strip
 * fades its mark from the old tab to the new one, and a screenshot or scan
 * taken inside that fade shows the OLD tab as the open one. Only finite
 * animations are awaited; a spinner that runs forever is its own state.
 *
 * An animation starts on a frame after the change that causes it: a sheet
 * opened by a press begins its enter on a later frame, and a font that swaps
 * in restyles the text. So the fonts are waited for and two frames drawn
 * first, and rest counts only once it holds across one more frame.
 */
export async function transitionsDone(page: Page): Promise<void> {
  const left = await page.evaluate(async () => {
    const finite = () =>
      document
        .getAnimations()
        .filter(
          (a) =>
            a.playState === "running" &&
            Number.isFinite(a.effect?.getComputedTiming().endTime ?? Infinity),
        );
    const frame = () =>
      new Promise<void>((done) => requestAnimationFrame(() => done()));
    await document.fonts.ready;
    await frame();
    await frame();
    const deadline = Date.now() + 10_000;
    for (let running = finite(); ; running = finite()) {
      if (running.length === 0) {
        await frame();
        if (finite().length === 0) break;
        continue;
      }
      if (Date.now() > deadline) {
        return running.map((a) =>
          a instanceof CSSTransition
            ? a.transitionProperty
            : a.constructor.name,
        );
      }
      // A cancelled animation rejects `finished`; it is at rest either way.
      await Promise.race([
        Promise.allSettled(running.map((a) => a.finished)),
        new Promise((r) => setTimeout(r, 250)),
      ]);
    }
    return [];
  });
  if (left.length > 0) {
    throw new Error(`still animating after 10s: ${left.join(", ")}`);
  }
}
