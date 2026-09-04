import type { ConsoleMessage, Page } from "@playwright/test";

/**
 * Console-error and page-error listeners for the e2e suite. That this module is
 * the SOLE registration site is not a convention: `console-errors.spec.ts`'s
 * `only console-collectors.ts registers browser error listeners` scans every
 * `*.ts` in the directory and fails naming any other file that registers one.
 *
 * Consumers assert these arrays are EMPTY, and a negative assertion cannot tell
 * a working listener from a broken one — a wrong event name or a filter matching
 * nothing passes everywhere at once. `console-errors.spec.ts`'s positive control
 * fires both channels for real, so it is what can say NO about this module; the
 * ranging test above is what keeps a private copy from escaping that control.
 *
 * Listeners attach on call, so collect BEFORE navigation.
 */

/** Per-call-site differences, named here rather than forked into a second copy. */
export interface ConsoleCollectorOptions {
  /**
   * Prefix each entry with the message's origin URL. Needed where a spec sorts
   * expected from unexpected by REQUEST PATH, which the text alone cannot carry.
   */
  readonly withSource?: boolean;
}

/**
 * Type filter for the collectors below; widening or narrowing it goes RED in
 * `console-errors.spec.ts`'s positive control.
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
 * Both channels into ONE array, for the sites whose assertion does not separate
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
