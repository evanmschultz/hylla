// @vitest-environment node

import path from "node:path";
import { resolveConfig } from "vite";
import { describe, expect, it } from "vitest";

const appDir = path.resolve(__dirname, "../..");

/** The page entries a production build of `mode` emits. */
async function buildEntries(mode: string): Promise<string[]> {
  const config = await resolveConfig(
    {
      configFile: path.join(appDir, "vite.config.ts"),
      root: appDir,
      mode,
      logLevel: "silent",
    },
    "build",
    mode,
  );
  const input = config.build.rolldownOptions.input;
  if (!input || typeof input !== "object" || Array.isArray(input)) {
    throw new Error(`build input for ${mode} is not a named entry map`);
  }
  return Object.keys(input).sort();
}

describe("shipped page entries", () => {
  // The graph and the board are panes of the one app window, so a
  // shipped build carries no page that could open either on its own.
  it("desktop build ships the app window and settings only", async () => {
    expect(await buildEntries("production")).toEqual(["main", "settings"]);
  });

  it("phone build ships its one page", async () => {
    expect(await buildEntries("mobile")).toEqual(["mobile"]);
  });
});
