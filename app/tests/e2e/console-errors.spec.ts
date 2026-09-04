import { readFileSync, readdirSync } from "node:fs";
import path from "node:path";

import { expect, test } from "@playwright/test";
import {
  collectBrowserErrors,
  collectConsoleErrors,
  collectPageErrors,
} from "./console-collectors";

/**
 * POSITIVE CONTROL plus RANGING LOCK for `console-collectors.ts`.
 *
 * Consumer assertions are all `toHaveLength(0)`, so a listener wired to the
 * wrong event or a filter matching nothing passes every one of them at once: the
 * shared module is otherwise unfalsifiable. The controls here fire both channels
 * for real against the live app and assert the capture, one per exported
 * collector, so a break in any of the three goes RED.
 *
 * A spec defining its own listeners is outside every control's reach, so
 * `only console-collectors.ts registers browser error listeners` reads the whole
 * directory off disk and names any file that does.
 */

/** Unique literals, so a capture can be matched exactly rather than by substring. */
const CONSOLE_MARKER = "HYLLA_POSCTL_CONSOLE_ERROR_9f21";
const PAGE_ERROR_MARKER = "HYLLA_POSCTL_PAGE_ERROR_9f21";
const MERGED_CONSOLE_MARKER = "HYLLA_POSCTL_MERGED_CONSOLE_9f21";
const MERGED_PAGE_MARKER = "HYLLA_POSCTL_MERGED_PAGE_9f21";

const SPEC_DIR = import.meta.dirname;

/** The one module allowed to register a browser error listener. */
const COLLECTOR_MODULE = "console-collectors.ts";

/**
 * Any Node event-emitter registration for either channel, on any receiver, so a
 * copy hiding behind `context`, `addListener` or `once` is still caught. Written
 * so the pattern does not match its own source, which would name this file.
 */
const LISTENER_REGISTRATION =
  /\.(?:on|once|addListener|prependListener|prependOnceListener)\(\s*["'`](?:console|pageerror)["'`]/g;

/** Every `*.ts` under `dir`, POSIX-relative, recursively. */
function typescriptFilesUnder(dir: string, prefix = ""): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const rel = prefix === "" ? entry.name : `${prefix}/${entry.name}`;
    if (entry.isDirectory()) {
      out.push(...typescriptFilesUnder(path.join(dir, entry.name), rel));
    } else if (entry.name.endsWith(".ts")) {
      out.push(rel);
    }
  }
  return out.sort();
}

/** `file:line` for each registration outside the collector module. */
function registrationsOutsideCollectors(): string[] {
  const out: string[] = [];
  for (const file of typescriptFilesUnder(SPEC_DIR)) {
    if (file === COLLECTOR_MODULE) continue;
    const lines = readFileSync(path.join(SPEC_DIR, file), "utf8").split("\n");
    lines.forEach((line, index) => {
      LISTENER_REGISTRATION.lastIndex = 0;
      if (LISTENER_REGISTRATION.test(line)) out.push(`${file}:${index + 1}`);
    });
  }
  return out;
}

test.describe("console + pageerror collector control", () => {
  test("captures a real console error and a real page error with their text", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "collector wiring is viewport-agnostic; runs once",
    );
    const consoleErrors = collectConsoleErrors(page);
    const pageErrors = collectPageErrors(page);

    // The real app over the live backend, not `about:blank`: the collectors
    // under control are only ever attached to this page.
    await page.goto("/");
    await expect(page.locator("#root")).toBeAttached();

    // Provoked FROM THE PAGE, so the whole listener path runs. No Tauri stub:
    // assertions here are positive, so the shell's own mount errors are
    // harmless noise rather than something to paper over.
    await page.evaluate((marker) => console.error(marker), CONSOLE_MARKER);
    // Thrown out of a timer, because a throw inside `evaluate` is reported to
    // the caller and never reaches the page-error channel as an uncaught
    // exception.
    await page.evaluate((marker) => {
      setTimeout(() => {
        throw new Error(marker);
      }, 0);
    }, PAGE_ERROR_MARKER);

    // Polled: both channels arrive over CDP after the provoking call returns.
    // `toContain` on an array is element equality, so a longer neighbouring
    // message cannot satisfy either assertion.
    await expect.poll(() => consoleErrors).toContain(CONSOLE_MARKER);
    await expect.poll(() => pageErrors).toContain(PAGE_ERROR_MARKER);
  });

  test("merges a real console error and a real page error into one array", async ({
    page,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "collector wiring is viewport-agnostic; runs once",
    );
    // `collectBrowserErrors` has its own sink and its own registration order, so
    // the single-channel control above cannot say NO about it, and no consumer
    // can either: they all assert emptiness.
    const merged = collectBrowserErrors(page);

    await page.goto("/");
    await expect(page.locator("#root")).toBeAttached();

    await page.evaluate(
      (marker) => console.error(marker),
      MERGED_CONSOLE_MARKER,
    );
    await page.evaluate((marker) => {
      setTimeout(() => {
        throw new Error(marker);
      }, 0);
    }, MERGED_PAGE_MARKER);

    // ONE array holds both, so a dropped attach on either side goes RED here.
    await expect.poll(() => merged).toContain(MERGED_CONSOLE_MARKER);
    await expect.poll(() => merged).toContain(MERGED_PAGE_MARKER);
  });

  test("only console-collectors.ts registers browser error listeners", () => {
    expect(
      registrationsOutsideCollectors(),
      `browser error listeners outside ${COLLECTOR_MODULE}; these sites bypass the positive controls in this file — route them through the shared collectors`,
    ).toEqual([]);
  });
});
