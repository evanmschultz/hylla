import { copyFileSync, mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { WebDriver } from "./webdriver";

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const HOME = process.env.HYLLA_REALAPP_HOME;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;

// A served front end does not enforce the embedded app's CSP.
describe.skipIf(WEBDRIVER === undefined || HOME === undefined)(
  "local PDF in the embedded desktop app",
  () => {
    let wd: WebDriver;

    beforeAll(async () => {
      wd = await WebDriver.open(WEBDRIVER as string);
      await wd.until("the IPC bridge", async () =>
        (await wd.run<boolean>(
          "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
        ))
          ? true
          : null,
      );
    });

    afterAll(async () => {
      await wd?.close();
    });

    it("draws a local PDF through the asset protocol", async () => {
      const origin = await wd.run<{ protocol: string; hostname: string }>(
        "return { protocol: location.protocol, hostname: location.hostname };",
      );
      expect(origin).toEqual({ protocol: "tauri:", hostname: "localhost" });
      await wd.run(`window.__localPdfViolations = [];
        document.addEventListener('securitypolicyviolation', (event) => {
          window.__localPdfViolations.push({
            directive: event.effectiveDirective,
            blocked: event.blockedURI,
          });
        });`);
      const pdf = path.join(HOME as string, "local-asset.pdf");
      copyFileSync("tests/e2e/fixtures/twelve-pages.pdf", pdf);
      const row = await wd.until("the local PDF in the file list", () =>
        wd.find(`[data-fs-path="${pdf}"]`),
      );
      await wd.click(row);
      await wd.until("the PDF's first drawn page", async () => {
        const state = await wd.run<{
          drawn: boolean;
          error: string | null;
          violations: unknown[];
        }>(`return {
          drawn: document.querySelector('[data-testid="editor-pdf"] [data-pdf-page="1"][data-drawn="drawn"]') !== null,
          error: document.querySelector('[role="alert"][data-tone="error"]')?.textContent ?? null,
          violations: window.__localPdfViolations,
        };`);
        if (state.error) throw new Error(JSON.stringify(state));
        return state.drawn ? true : null;
      });
      expect(
        await wd.run<string>(
          `return document.querySelector('[data-testid="pdf-page-count"]')?.textContent ?? '';`,
        ),
      ).toContain("12");
      expect(
        await wd.run<unknown[]>("return window.__localPdfViolations;"),
      ).toEqual([]);
      if (SHOTS) {
        const painted = await wd.runAsync<boolean>(
          `const done = arguments[arguments.length - 1];
           requestAnimationFrame(() => requestAnimationFrame(() => done(true)));
           setTimeout(() => done(false), 3000);`,
        );
        expect(painted, "the window is not painting").toBe(true);
        mkdirSync(SHOTS, { recursive: true });
        writeFileSync(path.join(SHOTS, "local-pdf.png"), await wd.screenshot());
      }
    }, 60_000);
  },
);
