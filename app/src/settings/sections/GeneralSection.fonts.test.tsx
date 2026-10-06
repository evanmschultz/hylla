// @vitest-environment jsdom

import { act, cleanup, render, screen } from "@testing-library/react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";

/** Every settings write, as the desktop host receives it. */
const ipc = vi.hoisted(() => ({
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string, args: Record<string, unknown>) => {
    ipc.calls.push({ cmd, args });
    // The font lookup as `fonts.rs` answers: one installed font, by name.
    if (cmd === "installed_font_family") {
      if (args.name === "IosevkaTerm Nerd Font Mono") {
        return { family: args.name, system: false, bold: true };
      }
      throw { kind: "not_installed", family: args.name };
    }
    return [];
  }),
}));
vi.mock("@tauri-apps/api/event", () => ({
  emit: vi.fn(async () => {}),
  listen: vi.fn(async () => () => {}),
}));
vi.mock("@tauri-apps/plugin-autostart", () => ({
  enable: vi.fn(async () => {}),
  disable: vi.fn(async () => {}),
  isEnabled: vi.fn(async () => false),
}));
vi.mock("@/modules/theme", () => ({
  useTheme: () => ({ mode: "system", setMode: () => {} }),
}));
vi.mock("./UpdatesSettings", () => ({ UpdatesSettings: () => null }));
vi.mock("./ReplayRingSetting", () => ({ ReplayRingSetting: () => null }));
vi.mock("@/mobile/UnlockWithSetting", () => ({
  UnlockWithSetting: () => null,
}));

import { usePreferencesStore } from "@/modules/settings/preferences";
import { GeneralSection } from "./GeneralSection";

beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

beforeEach(() => {
  ipc.calls = [];
  usePreferencesStore.setState({
    terminalFontOverride: true,
    terminalFontNotice: false,
    codeFontWeight: "normal",
  });
});

afterEach(() => {
  cleanup();
});

const noticeWrites = () =>
  ipc.calls.filter(
    (c) =>
      c.cmd === "hylla_app_store_set" && c.args.key === "terminalFontNotice",
  );

describe("the note that the font update turned the terminal's own font on", () => {
  it("says what happened and how to undo it, and is cleared so it shows once", async () => {
    usePreferencesStore.setState({ terminalFontNotice: true });
    await act(async () => {
      render(<GeneralSection />);
    });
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
    await act(async () => {
      render(<GeneralSection />);
    });
    expect(screen.queryByRole("status", { name: /font update/i })).toBeNull();
    expect(noticeWrites()).toEqual([]);
  });
});

describe("a font the terminal cannot draw", () => {
  const lookups = () =>
    ipc.calls.filter((c) => c.cmd === "installed_font_family");

  it("is said beside the terminal's own font box, which names it", async () => {
    usePreferencesStore.setState({
      terminalFontOverride: true,
      terminalFontFamily: "No Such Font",
      codeFontFamily: "",
    });
    await act(async () => {
      render(<GeneralSection />);
    });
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
    await act(async () => {
      render(<GeneralSection />);
    });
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
    await act(async () => {
      render(<GeneralSection />);
    });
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
    await act(async () => {
      render(<GeneralSection />);
    });
    const select = screen.getByRole("combobox", { name: "Code font weight" });
    expect(select.textContent).toMatch(/Light/);
  });
});
