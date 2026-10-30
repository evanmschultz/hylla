import { collectBrowserErrors } from "./console-collectors";
import { test as base, expect } from "./protocol-capture";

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
  readonly documents: readonly object[];
  readonly viteEvents: readonly object[];
  /** Lets errors matching `pattern` pass: the test provokes them on purpose. */
  expect(pattern: RegExp): void;
}

export const test = base.extend<{ browserErrors: BrowserErrors }>({
  browserErrors: [
    async ({ page }, use, testInfo) => {
      const scriptFailures: object[] = [];
      const navigations: object[] = [];
      const documents: object[] = [];
      const viteEvents: object[] = [];
      page.on("request", (request) => {
        if (
          request.isNavigationRequest() &&
          request.frame() === page.mainFrame()
        )
          documents.push({ url: request.url(), at: Date.now() });
      });
      page.on("websocket", (socket) => {
        socket.on("framereceived", ({ payload }) => {
          if (typeof payload !== "string") return;
          try {
            const event = JSON.parse(payload);
            if (
              ["connected", "full-reload", "update", "error"].includes(
                event.type,
              )
            )
              viteEvents.push({
                url: socket.url().split("?")[0],
                event,
                at: Date.now(),
              });
          } catch {
            // Non-JSON sockets are not Vite's event stream.
          }
        });
      });
      page.on("requestfailed", (request) => {
        if (request.resourceType() === "script")
          scriptFailures.push({
            url: request.url(),
            error: request.failure()?.errorText,
            page: page.url(),
            at: Date.now(),
          });
      });
      page.on("response", (response) => {
        if (
          response.request().resourceType() === "script" &&
          response.status() >= 400
        )
          scriptFailures.push({
            url: response.url(),
            status: response.status(),
            contentType: response.headers()["content-type"],
            at: Date.now(),
          });
      });
      page.on("framenavigated", (frame) => {
        if (frame === page.mainFrame())
          navigations.push({ url: frame.url(), at: Date.now() });
      });
      const seen = collectBrowserErrors(page);
      const expected: RegExp[] = [];
      await use({
        seen,
        documents,
        viteEvents,
        expect: (pattern) => expected.push(pattern),
      });
      const unexpected = seen.filter((e) => !expected.some((p) => p.test(e)));
      if (
        unexpected.length > 0 ||
        testInfo.status !== testInfo.expectedStatus
      ) {
        const body = JSON.stringify({
          scriptFailures,
          navigations,
          documents,
          viteEvents,
          errors: seen,
        });
        console.log("module-load-diagnostic", body);
        await testInfo.attach("module-load-diagnostic", {
          body,
          contentType: "application/json",
        });
      }
      // An expect() error, so a `test.fail` control keeps its worker.
      expect(unexpected, unexpected.join("\n")).toEqual([]);
    },
    { auto: true },
  ],
});

export { expect };
