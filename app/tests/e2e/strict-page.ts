import { test as base, expect } from "@playwright/test";
import { collectBrowserErrors } from "./console-collectors";

/**
 * The Playwright `test` for specs whose page is a mount page or a stubbed
 * Tauri page: every console error and every page error fails the test, so an
 * error those pages start to throw is a red instead of a line nobody reads.
 *
 * Mount and stub pages stand in for the app, and an error they log is either a
 * stand-in answering in the wrong shape or the product mishandling an answer.
 * Both hide the next real failure, so none is let through by default.
 *
 * A test that provokes an error on purpose names it with
 * `browserErrors.expect(pattern)`; only errors matching a named pattern pass.
 * Listeners attach before the test body runs, so errors during `goto` count.
 * The positive controls in `console-errors.spec.ts` prove a console error and
 * a page error each turn a test red here.
 */
export interface BrowserErrors {
  /** Every error seen so far, in order. */
  readonly seen: readonly string[];
  /** Lets errors matching `pattern` pass: the test provokes them on purpose. */
  expect(pattern: RegExp): void;
}

/**
 * The product's words for a desktop it cannot reach, on a mount page served
 * with no Tauri bridge: a listen or a call finds no `transformCallback` or
 * `invoke`, and the product says so in its own words instead of leaving the
 * failure unhandled. A page with a bridge defines both, so this cannot match
 * an error there.
 */
export const NO_DESKTOP =
  /^\[hylla\] [^:]+: TypeError: .*(transformCallback|invoke)/;

export const test = base.extend<{ browserErrors: BrowserErrors }>({
  browserErrors: [
    async ({ page }, use) => {
      const seen = collectBrowserErrors(page);
      const expected: RegExp[] = [];
      await use({ seen, expect: (pattern) => expected.push(pattern) });
      const unexpected = seen.filter((e) => !expected.some((p) => p.test(e)));
      // An expect() error, so a `test.fail` control keeps its worker.
      expect(unexpected, unexpected.join("\n")).toEqual([]);
    },
    { auto: true },
  ],
});

export { expect };
