import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/path", () => ({
  appConfigDir: async () => "/cfg",
  join: async (...parts: string[]) => parts.join("/"),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ emit: vi.fn(), listen: vi.fn() }));
vi.mock("@/modules/workspace", () => ({ currentWorkspaceEnv: () => null }));

import {
  isThemeFilePath,
  LEGACY_THEME_FILE_EXT,
  THEME_FILE_EXT,
  THEME_IMPORT_ACCEPT,
  themeFilePath,
} from "./themeFiles";

describe("theme files", () => {
  it("writes .hylla-theme files", async () => {
    expect(THEME_FILE_EXT).toBe(".hylla-theme");
    expect(await themeFilePath("mine")).toBe("/cfg/themes/mine.hylla-theme");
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
