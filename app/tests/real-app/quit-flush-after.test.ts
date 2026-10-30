import { readFileSync } from "node:fs";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { openDriver } from "./links-relaunch";
import {
  boardDraft,
  declaredFor,
  deviceDraft,
  FILE,
  type Made,
  WAIT_MS,
} from "./quit-flush";
import type { WebDriver } from "./webdriver";

// The second half of the quit proof; `quit-flush.ts` says how both run.
describe.skipIf(!declaredFor("after"))("after the app relaunched", () => {
  let wd: WebDriver;

  beforeAll(async () => {
    wd = await openDriver();
  }, 60_000);

  afterAll(async () => {
    await wd?.close();
  });

  it("what was written before the quit is there", async () => {
    const made = JSON.parse(readFileSync(FILE as string, "utf8")) as Made;
    if (made.mode === "storage") {
      const value = await wd.run<string | null>(
        "return localStorage.getItem(arguments[0]);",
        made.key,
      );
      console.log(
        `QUIT_FLUSH_RESULT mode=storage wait_ms=${WAIT_MS} key=${made.key} kept=${JSON.stringify(value)}`,
      );
      expect(value).toBe(made.value);
      return;
    }
    // Read before the box opens: an open box saves its own copy to the board.
    const board = await boardDraft(wd, made.host);
    const device = await deviceDraft(wd, made.host);
    console.log(
      `QUIT_FLUSH_RESULT mode=board wait_ms=${WAIT_MS} board=${JSON.stringify(board?.text ?? null)} board_at=${board?.at ?? null} quit_at=${new Date(made.quitAt).toISOString()} device=${JSON.stringify(device)}`,
    );
    expect({ board: board?.text ?? null, device }).toEqual({
      board: made.last,
      device: made.last,
    });
    // Saved before the quit, never by the relaunched page.
    expect(Date.parse(board?.at as string)).toBeLessThanOrEqual(
      made.quitAt + 1000,
    );
  }, 240_000);
});
