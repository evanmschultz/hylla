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
  THEME_FILE_EXT,
  THEME_IMPORT_ACCEPT,
  themeFilePath,
} from "./themeFiles";

describe("theme files", () => {
  it("writes .hylla-theme files", async () => {
    expect(THEME_FILE_EXT).toBe(".hylla-theme");
    expect(await themeFilePath("mine")).toBe("/cfg/themes/mine.hylla-theme");
  });

  it("recognises both .hylla-theme and existing .terax-theme files", () => {
    expect(isThemeFilePath("/cfg/themes/mine.hylla-theme")).toBe(true);
    expect(isThemeFilePath("/cfg/themes/OLD.TERAX-THEME")).toBe(true);
    expect(isThemeFilePath("/cfg/themes/notes.json")).toBe(false);
  });

  it("offers both extensions in the import picker", () => {
    const accepted = THEME_IMPORT_ACCEPT.split(",");
    expect(accepted).toContain(".hylla-theme");
    expect(accepted).toContain(".terax-theme");
    expect(accepted).toContain(".json");
  });
});
