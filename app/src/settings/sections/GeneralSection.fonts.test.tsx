// @vitest-environment jsdom

import { usePreferencesStore } from "@/modules/settings/preferences";
import { ThemeProvider } from "@/modules/theme";
import { act, cleanup, render, screen } from "@testing-library/react";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import { GeneralSection } from "./GeneralSection";
import { type Call, settingsHost } from "./settingsHost.test-support";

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

/** Every native call the section made. */
let calls: Call[];

beforeEach(() => {
  usePreferencesStore.setState({
    terminalFontOverride: true,
    terminalFontNotice: false,
    codeFontWeight: "normal",
  });
  ({ calls } = settingsHost({
    // The font lookup as `fonts.rs` answers: one installed font, by name.
    installed_font_family: ({ name }) => {
      if (name === "IosevkaTerm Nerd Font Mono") {
        return { family: name, system: false, bold: true };
      }
      throw { kind: "not_installed", family: name };
    },
  }));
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

const noticeWrites = () =>
  calls.filter(
    (c) =>
      c.cmd === "hylla_app_store_set" && c.args.key === "terminalFontNotice",
  );

describe("the note that the font update turned the terminal's own font on", () => {
  it("says what happened and how to undo it, and is cleared so it shows once", async () => {
    usePreferencesStore.setState({ terminalFontNotice: true });
    await general();
    const note = screen.getByRole("status", { name: /font update/i });
    expect(note.textContent).toMatch(/Own font for the terminal/);
    expect(note.textContent).toMatch(/turn it off/i);
    expect(noticeWrites()).toEqual([
      {
        cmd: "hylla_app_store_set",
        args: { store: "settings", key: "terminalFontNotice", value: false },
      },
    ]);
  });

  it("is not shown once said", async () => {
    await general();
    expect(screen.queryByRole("status", { name: /font update/i })).toBeNull();
    expect(noticeWrites()).toEqual([]);
  });
});

describe("a font the terminal cannot draw", () => {
  const lookups = () => calls.filter((c) => c.cmd === "installed_font_family");

  it("is said beside the terminal's own font box, which names it", async () => {
    usePreferencesStore.setState({
      terminalFontOverride: true,
      terminalFontFamily: "No Such Font",
      codeFontFamily: "",
    });
    await general();
    const note = await screen.findByTestId("terminal-font-family-problem");
    expect(note.getAttribute("role")).toBe("alert");
    expect(note.textContent).toMatch(/can't use this font/);
    expect(note.textContent).toMatch(
      /No installed font is named "No Such Font"/,
    );
    expect(note.textContent).toMatch(/fallback font/);
    const box = screen.getByRole("textbox", { name: "Terminal font" });
    expect(box.getAttribute("aria-describedby")).toBe(note.id);
    expect(box.getAttribute("aria-invalid")).toBe("true");
    expect(screen.queryByTestId("code-font-family-problem")).toBeNull();
  });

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

  it("an installed font is said nowhere", async () => {
    usePreferencesStore.setState({
      terminalFontOverride: true,
      terminalFontFamily: "IosevkaTerm Nerd Font Mono",
    });
    await general();
    await vi.waitFor(() =>
      expect(lookups().map((c) => c.args.name)).toContain(
        "IosevkaTerm Nerd Font Mono",
      ),
    );
    await act(async () => {});
    expect(screen.queryByTestId("terminal-font-family-problem")).toBeNull();
    expect(screen.queryByTestId("code-font-family-problem")).toBeNull();
  });
});

describe("the General code weight", () => {
  it("is offered under Fonts, Thin to Bold, showing the saved weight", async () => {
    usePreferencesStore.setState({ codeFontWeight: "300" });
    await general();
    const select = screen.getByRole("combobox", { name: "Code font weight" });
    expect(select.textContent).toMatch(/Light/);
  });
});

describe("the bold weight, beside each weight picker", () => {
  it("by default says what bold draws at: the chosen weight + 300", async () => {
    usePreferencesStore.setState({
      codeFontWeight: "300",
      codeFontBoldWeight: "auto",
      terminalFontOverride: true,
      terminalFontWeight: "normal",
      terminalFontBoldWeight: "auto",
    });
    await general();
    const code = screen.getByRole("combobox", { name: "Code bold weight" });
    expect(code.textContent).toBe("Auto: Semi-Bold");
    const term = screen.getByRole("combobox", { name: "Terminal bold weight" });
    expect(term.textContent).toBe("Auto: Bold");
  });

  it("shows a chosen bold weight by its name", async () => {
    usePreferencesStore.setState({
      codeFontWeight: "300",
      codeFontBoldWeight: "300",
    });
    await general();
    const code = screen.getByRole("combobox", { name: "Code bold weight" });
    expect(code.textContent).toBe("Light");
  });
});
