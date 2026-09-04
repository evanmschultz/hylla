import type { ConsoleMessage, Page } from "@playwright/test";

/**
 * Console-error and page-error listeners for the e2e suite. Sole registration
 * site under `app/tests/e2e` exactly as far as the lock ranges:
 * `console-errors.spec.ts`'s `only console-collectors.ts registers browser error
 * listeners` reads the `*.ts` files under that one directory, recursively, and
 * fails naming any other file that spells a registration in a form its pattern
 * reaches. `playwright.config.ts`, fixtures and anything outside that directory
 * are not scanned, so nothing here is claimed about them.
 *
 * Most consumers assert these arrays are EMPTY; `search.spec.ts` and
 * `settings-models.spec.ts` assert a filtered derivative. Either way a negative
 * assertion cannot tell a working listener from a broken one — a wrong event
 * name or a filter matching nothing passes it. The positive controls in
 * `console-errors.spec.ts` fire the channels for real, so they are what can say
 * NO about this module: the first two cover the DEFAULT option set, the
 * remaining three cover the `withSource` branch below — its url-truthy arm and
 * both measured origins of its `<console>` fallback. Only the first two fire
 * the page-error channel; those three fire console alone.
 *
 * Listeners attach on call, so collect BEFORE navigation.
 */

/** Per-call-site differences, named here rather than forked into a second copy. */
export interface ConsoleCollectorOptions {
  /**
   * Prefix entries with the message's origin URL. Needed where a spec sorts
   * expected from unexpected by REQUEST PATH, which the text alone cannot carry.
   *
   * Skipping the prefix goes RED in `console-errors.spec.ts`'s `prefixes a
   * captured console error with its source when withSource is set`, which
   * asserts the `: ` terminator and not the prefix VALUE — so a changed url
   * shape is invisible to it. That control runs the URL-TRUTHY arm because
   * under the dev server Vite's client patches `console`, so a page-side error
   * reports that module's url rather than an empty one; a built target ships no
   * such client and nothing here bounds it.
   *
   * The `<console>` fallback is covered TWICE, because two origins were
   * measured to leave `location().url` empty: an init script evaluated before
   * any document script, the only such MAIN-FRAME origin of the four tried, and
   * — under the dev server — a `javascript:` child frame, which reaches the same
   * sink because the filter below has no frame component. Both were measured
   * under the dev server; a built target ships a CSP
   * (`src-tauri/tauri.conf.json`) under which neither was measured, so nothing
   * here bounds either there.
   */
  readonly withSource?: boolean;
}

/**
 * Type filter for the collectors below. A narrowing that drops a
 * `console.error` goes RED in `console-errors.spec.ts`'s positive controls.
 * ONE shape is what this FILTER reads: `message.type()` is all of it, and
 * `ConsoleMessage` carries no frame accessor, so the child-frame control is a
 * second measured ORIGIN of that same shape rather than a second shape this can
 * tell apart. The two `location().url` values the controls present are read by
 * the PREFIX branch above, never here. A narrowing ON `message.type()` that
 * still admits `error` stays GREEN in those controls. A narrowing on TEXT is
 * caught only where it excludes one of the five controls' own messages: one
 * excluding `Failed to load resource` texts is caught by nothing in this suite.
 * Widening is invisible to those controls, their `toContain` being monotone
 * under extra entries, and reaches the consumer specs' `toHaveLength(0)` only
 * for traffic those specs do not themselves filter out.
 */
function isConsoleError(message: ConsoleMessage): boolean {
  return message.type() === "error";
}

function attachConsole(
  page: Page,
  sink: string[],
  { withSource = false }: ConsoleCollectorOptions,
): void {
  page.on("console", (message) => {
    if (!isConsoleError(message)) return;
    const source = withSource ? `${message.location().url || "<console>"}: ` : "";
    sink.push(`${source}${message.text()}`);
  });
}

function attachPageError(page: Page, sink: string[]): void {
  page.on("pageerror", (error) => sink.push(error.message));
}

/** Console messages of type `error`, by text. */
export function collectConsoleErrors(
  page: Page,
  options: ConsoleCollectorOptions = {},
): string[] {
  const errors: string[] = [];
  attachConsole(page, errors, options);
  return errors;
}

/** Uncaught page exceptions, by message. */
export function collectPageErrors(page: Page): string[] {
  const errors: string[] = [];
  attachPageError(page, errors);
  return errors;
}

/**
 * Both channels into a single array, for sites whose assertion does not separate
 * them. Merging at the sink rather than forking a second listener pair reuses
 * `isConsoleError` above instead of adding a filter the positive control in
 * `console-errors.spec.ts` would not reach.
 */
export function collectBrowserErrors(
  page: Page,
  options: ConsoleCollectorOptions = {},
): string[] {
  const errors: string[] = [];
  attachConsole(page, errors, options);
  attachPageError(page, errors);
  return errors;
}
