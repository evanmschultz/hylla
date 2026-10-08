// @vitest-environment jsdom

import { clearMocks } from "@tauri-apps/api/mocks";
import { BaseDirectory } from "@tauri-apps/api/path";
import { afterEach, describe, expect, it } from "vitest";
import { themeDesk } from "./themeDesk.test-support";
import {
  isThemeFilePath,
  LEGACY_THEME_FILE_EXT,
  THEME_FILE_EXT,
  THEME_IMPORT_ACCEPT,
  themeFilePath,
} from "./themeFiles";

afterEach(() => {
  clearMocks();
});

describe("theme files", () => {
  it("writes .hylla-theme files under the app's config folder", async () => {
    // The desktop resolves the folder and joins the path, as Tauri's path
    // plugin does; the module's own code runs for real.
    const sent = themeDesk({
      "plugin:path|resolve_directory": (args) => {
        if (args.directory !== BaseDirectory.AppConfig)
          throw new Error(`not the config folder: ${String(args.directory)}`);
        return "/cfg";
      },
      "plugin:path|join": (args) => (args.paths as string[]).join("/"),
    });
    expect(THEME_FILE_EXT).toBe(".hylla-theme");
    expect(await themeFilePath("mine")).toBe("/cfg/themes/mine.hylla-theme");
    expect(sent.map((s) => s.cmd)).toContain("plugin:path|resolve_directory");
  });

  it("recognises current and legacy theme files, in any case", () => {
    const legacy = `/cfg/themes/OLD${LEGACY_THEME_FILE_EXT.toUpperCase()}`;
    expect(isThemeFilePath("/cfg/themes/mine.hylla-theme")).toBe(true);
    expect(isThemeFilePath(legacy)).toBe(true);
    expect(isThemeFilePath("/cfg/themes/notes.json")).toBe(false);
  });

  it("offers both extensions in the import picker", () => {
    const accepted = THEME_IMPORT_ACCEPT.split(",");
    expect(accepted).toContain(".hylla-theme");
    expect(accepted).toContain(LEGACY_THEME_FILE_EXT);
    expect(accepted).toContain(".json");
  });
});
