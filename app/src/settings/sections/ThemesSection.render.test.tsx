// @vitest-environment jsdom
import { ThemeProvider } from "@/modules/theme";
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
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { settingsHost, themeAuthority } from "./settingsHost.test-support";
import { ThemesSection } from "./ThemesSection";

// The section, the theme provider, the custom-theme client and the settings
// store run for real; only the native side answers, through Tauri's own IPC
// mock, the theme list as the desktop's theme authority holds it. Installed
// before any module loads: some ask the host as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("settings");
  mocks.mockIPC(() => null);
});

// One desktop for the whole file: the custom-theme client keeps the last
// revision it saw for as long as the page lives, as it does in the app.
const themes = themeAuthority();

beforeEach(() => {
  settingsHost(themes.answers);
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

async function themesSection() {
  await act(async () => {
    render(
      <ThemeProvider>
        <ThemesSection />
      </ThemeProvider>,
    );
  });
}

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

async function importThroughInput(file: File, id: string) {
  const input = screen.getByLabelText<HTMLInputElement>("Import theme file");
  await act(async () => {
    fireEvent.change(input, { target: { files: [file] } });
  });
  await vi.waitFor(() => expect(themes.state.selected).toBe(id));
}

describe("ThemesSection theme import", () => {
  it("names the .hylla-theme extension and accepts both extensions", async () => {
    await themesSection();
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

  it("imports a .hylla-theme file, saved and selected on the desktop", async () => {
    await themesSection();
    await importThroughInput(themeFile("mine.hylla-theme", "mine"), "mine");
    expect(themes.state.records).toContainEqual(
      expect.objectContaining({ id: "mine", name: "Theme mine" }),
    );
    const alerts = screen.queryAllByRole("alert").map((a) => a.textContent);
    expect(alerts.join("\n")).not.toContain("mine.hylla-theme");
  });

  it("imports a legacy theme file, saved and selected on the desktop", async () => {
    await themesSection();
    await importThroughInput(
      themeFile(`old${LEGACY_THEME_FILE_EXT}`, "old"),
      "old",
    );
    expect(themes.state.records).toContainEqual(
      expect.objectContaining({ id: "old" }),
    );
  });
});
