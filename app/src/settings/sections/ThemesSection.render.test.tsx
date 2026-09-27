// @vitest-environment jsdom
import {
  LEGACY_THEME_FILE_EXT,
  THEME_IMPORT_ACCEPT,
} from "@/modules/theme/themeFiles";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const prefs = vi.hoisted(() => ({
  editorTheme: "auto",
  backgroundKind: "none",
  backgroundImageId: null,
  backgroundOpacity: 0.5,
  backgroundBlur: 0,
}));
const theme = vi.hoisted(() => ({
  setThemeId: vi.fn(async (id: string) => id),
  refreshThemeAuthority: vi.fn(async () => "terax-default"),
}));
const saveCustomTheme = vi.hoisted(() => vi.fn(async () => ({})));

vi.mock("@/modules/settings/preferences", () => ({
  usePreferencesStore: (select: (s: typeof prefs) => unknown) => select(prefs),
}));
vi.mock("@/modules/settings/store", () => ({
  EDITOR_THEME_AUTO: "auto",
  EDITOR_THEME_LABELS: {},
  EDITOR_THEME_MODE: {},
  EDITOR_THEMES: [],
  setThemeId: vi.fn(),
  setBackgroundBlur: vi.fn(),
  setBackgroundImageId: vi.fn(),
  setBackgroundKind: vi.fn(),
  setBackgroundOpacity: vi.fn(),
  setEditorTheme: vi.fn(),
}));
vi.mock("@/modules/theme", () => ({
  useTheme: () => ({
    themeId: "terax-default",
    resolvedMode: "dark",
    customThemes: [],
    customThemeConflicts: [],
    setThemeId: theme.setThemeId,
    refreshThemeAuthority: theme.refreshThemeAuthority,
  }),
}));
vi.mock("@/modules/theme/bgImageStore", () => ({
  deleteBgImage: vi.fn(),
  importBgImageFromFile: vi.fn(),
}));
vi.mock("@/modules/theme/customThemes", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/modules/theme/customThemes")>()),
  deleteCustomTheme: vi.fn(),
  repairCustomThemeIdentityConflicts: vi.fn(),
  restoreCustomThemeDeletion: vi.fn(),
  saveCustomTheme,
  selectAuthoritativeTheme: vi.fn(),
}));
vi.mock("@/modules/theme/themeFiles", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/modules/theme/themeFiles")>()),
  emitThemeEdit: vi.fn(),
  themeFilePath: vi.fn(),
}));
vi.mock("@/modules/workspace", () => ({ currentWorkspaceEnv: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({
  convertFileSrc: vi.fn(),
  invoke: vi.fn(),
}));
vi.mock("@tauri-apps/api/webview", () => ({
  getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }),
}));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: vi.fn() }));

import { ThemesSection } from "./ThemesSection";

afterEach(() => {
  cleanup();
  saveCustomTheme.mockClear();
  theme.setThemeId.mockClear();
});

function themeFile(name: string, id: string): File {
  return new File(
    [
      JSON.stringify({
        id,
        name: `Theme ${id}`,
        variants: { dark: { colors: { background: "#000" } } },
      }),
    ],
    name,
  );
}

async function importThroughInput(file: File) {
  const input = screen.getByLabelText<HTMLInputElement>("Import theme file");
  await act(async () => {
    fireEvent.change(input, { target: { files: [file] } });
  });
  await vi.waitFor(() => expect(theme.setThemeId).toHaveBeenCalled());
}

describe("ThemesSection theme import", () => {
  it("names the .hylla-theme extension and accepts both extensions", () => {
    render(<ThemesSection />);
    expect(
      screen.getByRole("button", { name: "Import .hylla-theme" }),
    ).toBeTruthy();
    expect(
      screen.getByRole("button", {
        name: "Drop a .hylla-theme here or choose a file",
      }),
    ).toBeTruthy();
    const input = screen.getByLabelText<HTMLInputElement>("Import theme file");
    expect(input.getAttribute("accept")).toBe(THEME_IMPORT_ACCEPT);
    expect(THEME_IMPORT_ACCEPT.split(",")).toEqual(
      expect.arrayContaining([".hylla-theme", LEGACY_THEME_FILE_EXT]),
    );
    expect(document.body.textContent).not.toContain(LEGACY_THEME_FILE_EXT);
  });

  it("imports a .hylla-theme file through the real import handler", async () => {
    render(<ThemesSection />);
    await importThroughInput(themeFile("mine.hylla-theme", "mine"));
    expect(saveCustomTheme).toHaveBeenCalledWith(
      expect.objectContaining({ id: "mine", name: "Theme mine" }),
    );
    expect(theme.setThemeId).toHaveBeenCalledWith("mine");
    const alerts = screen.queryAllByRole("alert").map((a) => a.textContent);
    expect(alerts.join("\n")).not.toContain("mine.hylla-theme");
  });

  it("imports a legacy theme file through the real import handler", async () => {
    render(<ThemesSection />);
    await importThroughInput(themeFile(`old${LEGACY_THEME_FILE_EXT}`, "old"));
    expect(saveCustomTheme).toHaveBeenCalledWith(
      expect.objectContaining({ id: "old" }),
    );
    expect(theme.setThemeId).toHaveBeenCalledWith("old");
  });
});
