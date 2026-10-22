// @vitest-environment jsdom

import { usePreferencesStore } from "@/modules/settings/preferences";
import { ThemeProvider } from "@/modules/theme";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import { FONTS_NOTE, GeneralSection } from "./GeneralSection";
import { settingsHost } from "./settingsHost.test-support";

// The section, the settings store and the theme run for real; only the native
// side answers, through Tauri's own IPC mock. Installed before any module
// loads: some ask the host as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("settings");
  mocks.mockIPC(() => null);
});

beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

beforeEach(() => {
  usePreferencesStore.setState({
    terminalFontOverride: true,
    terminalFontNotice: false,
    codeFontWeight: "300",
    boldStep: 100,
  });
  settingsHost({
    // The font lookup as `fonts.rs` answers: one installed font, by name.
    installed_font_family: ({ name }) => {
      if (name === "IosevkaTerm Nerd Font Mono") {
        return { family: name, system: false, bold: true };
      }
      throw { kind: "not_installed", family: name };
    },
  });
});

afterEach(async () => {
  cleanup();
  // Unmounting unlistens asynchronously; the mocks it calls must still exist.
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

async function general() {
  await act(async () => {
    render(
      <ThemeProvider>
        <GeneralSection />
      </ThemeProvider>,
    );
  });
}

/** The titles of the rows under `root`, in order. */
const rowTitles = (root: Element) =>
  [...root.querySelectorAll('[data-slot="setting-row"]')].map((r) =>
    r.getAttribute("data-setting-title"),
  );

// DL-609 item 3: General holds only the global font settings.
describe("General's fonts", () => {
  it("are the global ones only: size, the two faces, weight and bold step", async () => {
    await general();
    expect(rowTitles(screen.getByTestId("global-fonts"))).toEqual([
      "Font size",
      "Interface font",
      "Code font",
      "Font weight",
      "Bold step",
    ]);
  });

  it("names the system font as the blank interface setting", async () => {
    usePreferencesStore.setState({ uiFontFamily: "" });
    await general();
    const field = screen.getByRole("textbox", { name: "Interface font" });
    expect(field.getAttribute("placeholder")).toBe("System font");
    expect(screen.getByText("Blank uses the system font.")).toBeTruthy();
  });

  it("hold no part's own size or font, and no bold picker of their own", async () => {
    await general();
    const titles = rowTitles(document.body).join("\n");
    // Notices name the terminal and the board; no row sizes or fonts them.
    expect(titles).not.toMatch(
      /(terminal|editor|sidebar|board).*(size|font|weight)|surface/i,
    );
    expect(screen.queryByTestId("surface-font-sizes")).toBeNull();
    expect(screen.queryByRole("combobox", { name: /bold weight/i })).toBeNull();
    expect(screen.queryByRole("switch", { name: /own font/i })).toBeNull();
  });

  // DL-609 item 4.
  it("carry a circled i that says every part shares them, and where a part is changed", async () => {
    await general();
    const fonts = screen.getByTestId("global-fonts");
    const info = screen.getByRole("button", { name: "About fonts" });
    expect(fonts.contains(info)).toBe(true);
    fireEvent.click(info);
    const note = screen.getByRole("dialog");
    expect(note.textContent).toBe(FONTS_NOTE);
    expect(FONTS_NOTE).toMatch(
      /every part of the app uses the same font and size/,
    );
    expect(FONTS_NOTE).toMatch(/in its own settings/);
  });

  it("offer the weight Thin to Bold, showing the saved one", async () => {
    await general();
    const select = screen.getByRole("combobox", { name: "Font weight" });
    expect(select.textContent).toMatch(/Light/);
  });
});

// DL-609 item 2: bold is the chosen weight plus the bold step.
describe("the bold step", () => {
  it("shows the step and the weight bold then draws at", async () => {
    await general();
    expect(
      screen.getByRole("combobox", { name: "Bold step" }).textContent,
    ).toBe("+100, bold 400");
  });

  it("follows the weight it sits on", async () => {
    usePreferencesStore.setState({ codeFontWeight: "normal", boldStep: 300 });
    await general();
    expect(
      screen.getByRole("combobox", { name: "Bold step" }).textContent,
    ).toBe("+300, bold 700");
  });
});

describe("a Code font the terminal cannot draw", () => {
  it("is said beside the Code font while the terminal follows it", async () => {
    usePreferencesStore.setState({
      terminalFontOverride: false,
      terminalFontFamily: "",
      codeFontFamily: "No Such Font",
    });
    await general();
    const note = await screen.findByTestId("code-font-family-problem");
    expect(note.textContent).toMatch(
      /No installed font is named "No Such Font"/,
    );
    const box = screen.getByRole("textbox", { name: "Code font" });
    expect(box.getAttribute("aria-describedby")).toBe(note.id);
  });
});
