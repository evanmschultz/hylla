import type { ConsoleMessage, Page } from "@playwright/test";

/**
 * Console-error and page-error listeners for the e2e suite. Sole registration
 * site under `app/tests/e2e` exactly as far as the lock ranges:
 * `console-errors.spec.ts`'s `only console-collectors.ts registers browser error
 * listeners` reads the `*.ts` files in that one directory and fails naming any
 * other file that spells a registration. `playwright.config.ts`, fixtures and
 * anything outside that directory are not scanned, so nothing here is claimed
 * about them.
 *
 * Consumers assert these arrays are EMPTY, and a negative assertion cannot tell
 * a working listener from a broken one — a wrong event name or a filter matching
 * nothing passes such an assertion. The positive controls in
 * `console-errors.spec.ts` fire both channels for real, so they are what can say
 * NO about this module.
 *
 * Listeners attach on call, so collect BEFORE navigation.
 */

/** Per-call-site differences, named here rather than forked into a second copy. */
export interface ConsoleCollectorOptions {
  /**
   * Prefix entries with the message's origin URL. Needed where a spec sorts
   * expected from unexpected by REQUEST PATH, which the text alone cannot carry.
   */
  readonly withSource?: boolean;
}

/**
 * Type filter for the collectors below. NARROWING it drops the provoked error
 * and goes RED in `console-errors.spec.ts`'s positive controls. WIDENING it is
 * invisible to those controls — their `toContain` is monotone under extra
 * entries — and is caught instead by the consumer specs, whose
 * `toHaveLength(0)` then sees the ordinary non-error console traffic.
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
