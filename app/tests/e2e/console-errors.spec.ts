import { readFileSync, readdirSync } from "node:fs";
import path from "node:path";

import { expect, test } from "@playwright/test";
import {
  collectBrowserErrors,
  collectConsoleErrors,
  collectPageErrors,
} from "./console-collectors";

/**
 * POSITIVE CONTROLS plus RANGING LOCK for `console-collectors.ts`.
 *
 * Consumers assert emptiness, so a listener wired to the wrong event or a filter
 * matching nothing passes such an assertion: the shared module is otherwise
 * unfalsifiable. Two controls here fire both channels for real against the live
 * app and assert the capture — `collectConsoleErrors` with `collectPageErrors`
 * in the first, `collectBrowserErrors` in the second — so a dropped attach, or a
 * narrowing that drops a plain page-evaluated `console.error`, goes RED. They
 * sample only that shape: a narrowing still admitting it stays GREEN here. A
 * WIDENED filter is monotone under their `toContain` and reaches the consumer
 * specs only for traffic those specs do not themselves filter out.
 *
 * A spec defining its own listeners is outside both controls' reach, so
 * `only console-collectors.ts registers browser error listeners` reads the `*.ts`
 * files under this directory off disk and names the sites it finds.
 */

/** Unique literals, so a capture can be matched exactly rather than by substring. */
const CONSOLE_MARKER = "HYLLA_POSCTL_CONSOLE_ERROR_9f21";
const PAGE_ERROR_MARKER = "HYLLA_POSCTL_PAGE_ERROR_9f21";
const MERGED_CONSOLE_MARKER = "HYLLA_POSCTL_MERGED_CONSOLE_9f21";
const MERGED_PAGE_MARKER = "HYLLA_POSCTL_MERGED_PAGE_9f21";

const SPEC_DIR = import.meta.dirname;

/** Excluded from the ranging lock below; every other `*.ts` under SPEC_DIR is scanned. */
const COLLECTOR_MODULE = "console-collectors.ts";

/**
 * Textual guard over the SPELLED literal: a receiver, a dot, an event-emitter
 * method, then a quoted `console` or `pageerror`. `\s*` spans newlines, so a
 * formatter-wrapped call is matched too, and a copy hiding behind `context`,
 * `addListener` or `once` is matched by the method alternation.
 *
 * A plain backtick literal is in the quote class, so only a SUBSTITUTION
 * template escapes. DECLARED LIMITS, each of them a MISS this guard does not
 * catch: computed event names, bracket access (`page["on"]`), `.call`,
 * `Reflect.apply`, channel strings built by concatenation, substitution
 * templates, `page.waitForEvent`, a comment between `(` and the channel, and
 * whitespace between the method and its paren.
 *
 * Written so the pattern does not match its own source, which would name this
 * file.
 */
const LISTENER_REGISTRATION =
  /\.(?:on|once|addListener|prependListener|prependOnceListener)\(\s*["'`](?:console|pageerror)["'`]/g;

/** `*.ts` files under `dir`, POSIX-relative, recursively. */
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

/**
 * `file:line` per match outside the collector module. Scanned as whole file
 * text, not line by line, so a wrapped call is seen; the reported line is that
 * of the method token — the dot — which is the opening-call line unless the
 * receiver sits on its own line. Exclusion is exact POSIX-relative path
 * equality, so a `console-collectors2.ts` does not slip through it.
 */
function registrationsOutsideCollectors(): string[] {
  const out: string[] = [];
  for (const file of typescriptFilesUnder(SPEC_DIR)) {
    if (file === COLLECTOR_MODULE) continue;
    const text = readFileSync(path.join(SPEC_DIR, file), "utf8");
    LISTENER_REGISTRATION.lastIndex = 0;
    let match = LISTENER_REGISTRATION.exec(text);
    while (match !== null) {
      out.push(`${file}:${text.slice(0, match.index).split("\n").length}`);
      match = LISTENER_REGISTRATION.exec(text);
    }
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
    // under control are attached to this page just above.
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
    // the single-channel control above cannot say NO about it, and a consumer's
    // `toHaveLength(0)` cannot either.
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

    // A single array holds both, so a dropped attach on either side goes RED at
    // the two assertions below.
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
