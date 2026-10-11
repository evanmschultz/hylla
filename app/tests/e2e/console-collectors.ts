import type { ConsoleMessage, Page, Request } from "@playwright/test";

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
 * assertion cannot tell a working listener from a SILENT one — a wrong event
 * name or a filter matching nothing passes it. The positive controls in
 * `console-errors.spec.ts` fire the channels for real, so they are what can say
 * NO about this module: the first two cover the DEFAULT option set, the
 * remaining three cover the `withSource` branch below — its url-truthy arm and
 * both measured origins of its `<console>` fallback. Only the first two fire
 * the page-error channel; those three fire console alone. The two WebKit
 * controls there range the navigation-refused-load exclusion in both
 * directions.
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
  /**
   * Receives every page error left out as a load the page's own navigation
   * refused (see `isNavigationRefusedLoad`). For the controls in
   * `console-errors.spec.ts`, which must see that the error FIRED and was
   * excused, not merely that the sink stayed empty.
   */
  readonly excused?: string[];
}

/**
 * WebKit's report of a fetch or XHR it refused, as Playwright splits it into a
 * page error at the first colon: name `Fetch API cannot load http`, message
 * `/127.0.0.1:4952/kanban_board due to access control checks.`.
 */
const WEBKIT_REFUSED_NAME = /^(?:Fetch API|XMLHttpRequest) cannot load https?$/;
const WEBKIT_REFUSED_MESSAGE = / due to access control checks\.$/;

/**
 * Tracks whether the main frame is between starting a navigation and
 * committing it — the old document's teardown, where `pagehide`/`unload`
 * handlers and stray timers still run. WebKit refuses a cross-origin load
 * started there and reports it in the SAME words as a real CORS refusal, so
 * text alone cannot tell them apart; the window can. Measured on WebKit, a
 * refused teardown load arrives after the main-frame navigation request and
 * before `framenavigated`, on reload and on `goto` alike, with no request or
 * console event of its own. A real refusal outside that window is still
 * counted, and inside it still leaves its console line
 * (`Origin … is not allowed by Access-Control-Allow-Origin`) counted.
 */
function trackMainFrameNavigation(page: Page): () => boolean {
  let pending: Request | null = null;
  page.on("request", (request) => {
    if (request.isNavigationRequest() && request.frame() === page.mainFrame()) {
      pending = request;
    }
  });
  page.on("requestfailed", (request) => {
    if (request === pending) pending = null;
  });
  page.on("framenavigated", (frame) => {
    if (frame === page.mainFrame()) pending = null;
  });
  return () => pending !== null;
}

/** A WebKit load refusal raised while the main frame is mid-navigation. */
function isNavigationRefusedLoad(error: Error, navigating: boolean): boolean {
  return (
    navigating &&
    WEBKIT_REFUSED_NAME.test(error.name) &&
    WEBKIT_REFUSED_MESSAGE.test(error.message)
  );
}

/**
 * Type filter for the collectors below. A narrowing that drops one of the
 * marker messages goes RED in `console-errors.spec.ts`'s `console + pageerror
 * collector control`; a narrowing that spares them is unranged there.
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
    const source = withSource
      ? `${message.location().url || "<console>"}: `
      : "";
    sink.push(`${source}${message.text()}`);
  });
}

function attachPageError(
  page: Page,
  sink: string[],
  { excused }: ConsoleCollectorOptions,
): void {
  const navigating = trackMainFrameNavigation(page);
  page.on("pageerror", (error) => {
    if (isNavigationRefusedLoad(error, navigating())) {
      excused?.push(error.message);
      return;
    }
    sink.push(error.message);
  });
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

/**
 * Console messages of type `warning`, by text. Unranged by the controls in
 * `console-errors.spec.ts`; its consumers assert a warning IS present, so a
 * silent listener reddens them rather than passing.
 */
export function collectConsoleWarnings(page: Page): string[] {
  const warnings: string[] = [];
  page.on("console", (message) => {
    if (message.type() === "warning") warnings.push(message.text());
  });
  return warnings;
}

/** Uncaught page exceptions, by message. */
export function collectPageErrors(
  page: Page,
  options: ConsoleCollectorOptions = {},
): string[] {
  const errors: string[] = [];
  attachPageError(page, errors, options);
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
  attachPageError(page, errors, options);
  return errors;
}
