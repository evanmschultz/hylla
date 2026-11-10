import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { WebDriver } from "./webdriver";

const DRIVER = process.env.HYLLA_REALAPP_WEBDRIVER;

describe.skipIf(!DRIVER)("read-sync preference through desktop IPC", () => {
  let wd: WebDriver;

  beforeAll(async () => {
    wd = await WebDriver.open(DRIVER as string);
  });

  afterAll(async () => {
    if (wd) await wd.close();
  });

  it("persists both modes without changing delivery choices and refuses malformed input", async () => {
    const initial = await wd.invoke("hylla_notice_read_sync_get");
    expect("ok" in initial, JSON.stringify(initial)).toBe(true);
    if (!("ok" in initial)) throw new Error(JSON.stringify(initial));
    const original = (initial.ok as { preference: { sync: boolean } | null })
      .preference;
    expect(original).not.toBeNull();
    if (!original)
      throw new Error("The test app must seed its read-sync declaration");
    const delivery = await wd.invoke("hylla_notices_get");
    expect("ok" in delivery, JSON.stringify(delivery)).toBe(true);

    try {
      for (const sync of [false, true]) {
        const saved = await wd.invoke("hylla_notice_read_sync_set", {
          preference: { sync },
        });
        expect("ok" in saved, JSON.stringify(saved)).toBe(true);
        expect(await wd.invoke("hylla_notice_read_sync_get")).toEqual({
          ok: { preference: { sync } },
        });
        expect(await wd.invoke("hylla_notices_get")).toEqual(delivery);
      }
      for (const preference of [
        {},
        { sync: "false" },
        { sync: false, extra: true },
      ]) {
        const refused = await wd.invoke("hylla_notice_read_sync_set", {
          preference,
        });
        expect("err" in refused, JSON.stringify(refused)).toBe(true);
        expect(await wd.invoke("hylla_notice_read_sync_get")).toEqual({
          ok: { preference: { sync: true } },
        });
      }
    } finally {
      const restored = await wd.invoke("hylla_notice_read_sync_set", {
        preference: original,
      });
      expect("ok" in restored, JSON.stringify(restored)).toBe(true);
    }
  });
});
