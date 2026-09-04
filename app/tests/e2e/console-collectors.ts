import type { ConsoleMessage, Page } from "@playwright/test";

/**
 * ONE definition of the suite's console-error and page-error listeners.
 *
 * Every consumer asserts these arrays are EMPTY, and a negative assertion cannot
 * tell a working listener from a broken one — a wrong event name or a type
 * filter matching nothing would pass everywhere at once. Sharing one definition
 * is what puts all of them behind `console-errors.spec.ts`, which fires both
 * channels for real and so is the only thing that can say NO here.
 *
 * Listeners attach on call, so collect BEFORE `page.goto`.
 */

/** Per-call-site differences, named here rather than forked into a second copy. */
export interface ConsoleCollectorOptions {
  /**
   * Prefix each entry with the message's origin URL. Needed where a spec sorts
   * expected from unexpected by REQUEST PATH, which the text alone cannot carry.
   */
  readonly withSource?: boolean;
}

/** The type filter every console assertion in the suite rests on. */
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
 * them. Merging at the sink rather than in a second listener pair keeps the
 * filter above the only one in the suite.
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
