import { readFileSync } from "node:fs";
import path from "node:path";
import { decodeClose } from "@/lib/remote/frames";
import { RemoteError } from "@/lib/remote/rpcClient";
import { describe, expect, it } from "vitest";
import {
  ALIVE_KEY,
  answersWithin,
  RETRY_KEYS,
  readAliveCheck,
  readRetryPolicy,
  refusedBy,
  retryDelay,
} from "./reconnect";

/** The default the phone shell seeds into an empty store. */
function shipped(): Record<string, unknown> {
  return JSON.parse(
    readFileSync(
      path.resolve(
        __dirname,
        "../../../mobile/src-tauri/defaults/phone-link.json",
      ),
      "utf8",
    ),
  );
}

const POLICY = { firstMs: 100, maxMs: 700, attempts: 5 };

describe("reconnect declaration", () => {
  it("the shipped default is a whole declaration, with nothing left over", () => {
    const d = shipped();
    expect(readRetryPolicy((k) => d[k]).ok).toBe(true);
    expect(readAliveCheck((k) => d[k])).toEqual({ ok: true, ms: d[ALIVE_KEY] });
    expect(Object.keys(d).sort()).toEqual(
      [...Object.values(RETRY_KEYS), ALIVE_KEY].sort(),
    );
  });

  it("names the missing or unusable key, and never guesses a value", () => {
    for (const key of Object.values(RETRY_KEYS)) {
      const missing = { ...shipped() };
      delete missing[key];
      expect(readRetryPolicy((k) => missing[k])).toEqual({
        ok: false,
        problem: `\`${key}\` is not set`,
      });
      for (const bad of [0, -1, 1.5, "500", true]) {
        const wrong = { ...shipped(), [key]: bad };
        const read = readRetryPolicy((k) => wrong[k]);
        expect(read.ok, `${key}=${String(bad)}`).toBe(false);
        expect(read.ok ? "" : read.problem).toContain(`\`${key}\``);
      }
    }
    const inverted: Record<string, unknown> = {
      ...shipped(),
      [RETRY_KEYS.firstMs]: 900,
      [RETRY_KEYS.maxMs]: 100,
    };
    expect(readRetryPolicy((k) => inverted[k]).ok).toBe(false);
  });

  // The halves are read apart so they fail apart: a redial budget nobody can
  // read must still leave the phone able to notice a link that went silent, and
  // an unreadable check bound must still leave the redials running.
  it("neither half's unusable key reaches the other", () => {
    const noAlive = { ...shipped() };
    delete noAlive[ALIVE_KEY];
    expect(readRetryPolicy((k) => noAlive[k]).ok).toBe(true);
    expect(readAliveCheck((k) => noAlive[k])).toEqual({
      ok: false,
      problem: `\`${ALIVE_KEY}\` is not set`,
    });

    for (const key of Object.values(RETRY_KEYS)) {
      const broken = { ...shipped(), [key]: -1 };
      expect(readRetryPolicy((k) => broken[k]).ok, key).toBe(false);
      expect(readAliveCheck((k) => broken[k]).ok, key).toBe(true);
    }
    for (const bad of [0, -1, 1.5, "500", true]) {
      const wrong: Record<string, unknown> = {
        ...shipped(),
        [ALIVE_KEY]: bad,
      };
      const read = readAliveCheck((k) => wrong[k]);
      expect(read.ok, `${ALIVE_KEY}=${String(bad)}`).toBe(false);
      expect(read.ok ? "" : read.problem).toContain(`\`${ALIVE_KEY}\``);
    }
  });
});

describe("retryDelay", () => {
  it("doubles from the first wait up to the cap, then stops after the declared attempts", () => {
    const waits = [1, 2, 3, 4, 5, 6].map((n) => retryDelay(POLICY, n));
    expect(waits).toEqual([100, 200, 400, 700, 700, null]);
    expect(retryDelay(POLICY, 0)).toBe(null);
  });
});

describe("refusedBy", () => {
  it("stops only for the desktop's own no, never for a drop", () => {
    expect(refusedBy(decodeClose(4000, "rejected"))).toBe(true);
    expect(refusedBy(decodeClose(4006, "desktop_paused"))).toBe(true);
    expect(refusedBy(decodeClose(1006, "record failed"))).toBe(false);
    expect(refusedBy(decodeClose(1000, ""))).toBe(false);
    expect(refusedBy(undefined)).toBe(false);
  });
});

describe("answersWithin", () => {
  it("a reply, or any refusal the desktop sends, is the desktop answering", async () => {
    expect(await answersWithin(() => Promise.resolve([]), 50)).toBe(true);
    expect(
      await answersWithin(
        () =>
          Promise.reject(
            new Error(
              "not declared in Settings > Pairing > What the phone may start",
            ),
          ),
        50,
      ),
    ).toBe(true);
  });

  it("silence past the bound, or a dropped link, is not", async () => {
    expect(await answersWithin(() => new Promise(() => {}), 20)).toBe(false);
    expect(
      await answersWithin(
        () => Promise.reject(new RemoteError("disconnected", "link closed")),
        50,
      ),
    ).toBe(false);
  });
});
