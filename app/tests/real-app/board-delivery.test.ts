import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { WebDriver } from "./webdriver";

const URL = process.env.HYLLA_REALAPP_WEBDRIVER;
const SHOTS = process.env.HYLLA_REALAPP_SHOTS;
describe.skipIf(URL === undefined)("board delivery on the real desktop", () => {
  let wd: WebDriver;
  beforeAll(async () => {
    wd = await WebDriver.open(URL as string);
  });
  afterAll(async () => {
    await wd?.close();
  });
  async function ok(cmd: string, args: Record<string, unknown> = {}) {
    const result = await wd.invoke(cmd, args);
    if (!("ok" in result)) throw new Error(JSON.stringify(result.err));
    return result.ok;
  }
  it("saves exclusions in Settings and restores the original policy", async () => {
    const original = (await ok("hylla_board_delivery_settings_get")) as {
      skip_states: string[];
    };
    try {
      await ok("open_settings_window", { tab: "board" });
      const settings = await wd.windowShowing(/settings\.html/);
      await wd.switchTo(settings);
      // The boxes draw before the stored policy loads, inside a disabled
      // fieldset, and "Loading delivery settings…" is a status too. Waiting
      // for an enabled box means the policy is loaded, so a click toggles it
      // and the only status left to appear is the saved one.
      const activeSelector =
        '[data-testid="board-delivery"] input[type="checkbox"]:enabled';
      await expect.poll(() => wd.find(activeSelector)).not.toBeNull();
      const active = await wd.find(activeSelector);
      if (!active) throw new Error("Active checkbox missing");
      await wd.click(active);
      const save = await wd.find(
        '[data-testid="board-delivery"] button:enabled',
      );
      if (!save) throw new Error("Save delivery missing");
      await wd.click(save);
      await expect
        .poll(() => wd.find('[data-testid="board-delivery"] [role="status"]'))
        .not.toBeNull();
      const saved = (await ok("hylla_board_delivery_settings_get")) as {
        skip_states: string[];
      };
      expect(saved.skip_states.includes("active")).toBe(
        !original.skip_states.includes("active"),
      );
      if (SHOTS) {
        mkdirSync(SHOTS, { recursive: true });
        writeFileSync(
          path.join(SHOTS, "board-delivery-native.png"),
          await wd.screenshot(),
        );
      }
    } finally {
      await ok("hylla_board_delivery_settings_set", { settings: original });
      expect(await ok("hylla_board_delivery_settings_get")).toEqual(original);
    }
  });
});
