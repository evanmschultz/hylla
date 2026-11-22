import { readFileSync, rmSync } from "node:fs";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { WebDriver } from "./webdriver";

/**
 * THE APP OPENED AGAIN AFTER AN UPDATE THAT FOUND A FILE UNSAVED, ON THE REAL
 * DESKTOP APP. `update-waits.test.ts` left a file with unsaved changes when
 * the update quit the app. Here, on the same data directory and home, the
 * recovery store holds that text, the file is open again with it as unsaved
 * changes and no question, and the file on disk is as it was.
 *
 * Opt-in, as every test that opens a window is
 * (`real_app_update_keeps_shells` runs it after the first spec's app has
 * quit). Without the app it reports SKIP.
 *
 *   HYLLA_REALAPP_WEBDRIVER          the app's WebDriver, http://127.0.0.1:<port>
 *   HYLLA_REALAPP_UPDATE_WAITS_FILE  what the first spec made
 */

const WEBDRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;
const MADE = process.env.HYLLA_REALAPP_UPDATE_WAITS_FILE;
const declared = WEBDRIVER !== undefined && MADE !== undefined;

describe.skipIf(!declared)(
  "the app opened again after an update with a file unsaved",
  () => {
    let wd: WebDriver;
    let made: { root: string; file: string };

    beforeAll(async () => {
      made = JSON.parse(readFileSync(MADE as string, "utf8"));
      wd = await WebDriver.open(WEBDRIVER as string);
      await wd.until("the IPC bridge in the page", async () =>
        (await wd.run<boolean>(
          "return typeof window.__TAURI_INTERNALS__?.invoke === 'function'",
        ))
          ? true
          : null,
      );
    }, 60_000);

    afterAll(async () => {
      await wd?.close().catch(() => {});
      if (made?.root) rmSync(made.root, { recursive: true, force: true });
    });

    it("has the kept text in its recovery store, shows the file with it as unsaved changes, and leaves the file on disk as it was", async () => {
      // The store first: the copy is there whether or not the tab came back.
      const read = (await wd.invoke("hylla_recovery_load")) as {
        ok?: { records?: { key: string; body?: { draft?: unknown } }[] };
      };
      expect(read, `recovery load: ${JSON.stringify(read)}`).toHaveProperty(
        "ok",
      );
      const record = (read.ok?.records ?? []).find(
        (r) => r.key === `editor/${made.file}`,
      );
      expect(
        record,
        `no recovery copy of ${made.file}: ${JSON.stringify(read.ok)}`,
      ).toBeDefined();
      const kept = JSON.parse(String(record?.body?.draft)) as {
        content: string;
      };
      expect(kept.content).toContain("edited");
      expect(kept.content).toContain("first line");

      // The file's tab is back with the kept text; a tab restored behind
      // another one shows its text once it is the one on screen.
      await wd.until(
        "the kept text in the editor",
        async () => {
          const shown = await wd.run<boolean>(
            `return [...document.querySelectorAll(".cm-content")].some((c) => c.textContent.includes("edited"));`,
          );
          if (shown) return true;
          await wd.run(
            `[...document.querySelectorAll('[data-tab-kind="editor"]')]
               .find((t) => t.textContent.includes("notes.txt"))?.click();
             return true;`,
          );
          return null;
        },
        30_000,
      );
      await wd.until("the tab to say the file is unsaved", async () =>
        (await wd.run<boolean>(
          `return [...document.querySelectorAll(".sr-only")].some((s) =>
             s.textContent === "Unsaved changes" && s.parentElement?.textContent.includes("notes.txt"));`,
        ))
          ? true
          : null,
      );
      // Put back with no question.
      expect(
        await wd.run<string[]>(
          `return [...document.querySelectorAll('[role="alert"]')]
             .map((a) => a.textContent ?? "")
             .filter((text) => text.includes("Unsaved edits from"));`,
        ),
      ).toEqual([]);
      expect(readFileSync(made.file, "utf8")).toBe("first line\n");
    }, 120_000);
  },
);
