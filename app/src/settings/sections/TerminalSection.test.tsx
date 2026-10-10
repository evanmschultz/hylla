// @vitest-environment jsdom

import { usePreferencesStore } from "@/modules/settings/preferences";
import { ThemeProvider } from "@/modules/theme";
import { clearMocks } from "@tauri-apps/api/mocks";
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
import { BoardSection } from "./BoardSection";
import { SidebarSection } from "./SidebarSection";
import { type Call, settingsHost } from "./settingsHost.test-support";
import { TerminalSection } from "./TerminalSection";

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

let calls: Call[];

beforeEach(() => {
  usePreferencesStore.setState({
    fontSize: 11,
    terminalFontOverride: true,
    terminalFontNotice: false,
    terminalFontFamily: "",
    codeFontFamily: "",
    surfaceFontSizes: {},
  });
  ({ calls } = settingsHost({
    installed_font_family: ({ name }) => {
      if (name === "IosevkaTerm Nerd Font Mono") {
        return { family: name, system: false, bold: true };
      }
      throw { kind: "not_installed", family: name };
    },
    pty_sessions: () => [],
  }));
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

async function draw(Section: () => React.JSX.Element) {
  await act(async () => {
    render(
      <ThemeProvider>
        <Section />
      </ThemeProvider>,
    );
  });
}

const rowTitles = () =>
  [...document.querySelectorAll('[data-slot="setting-row"]')].map((r) =>
    r.getAttribute("data-setting-title"),
  );

// DL-608 item 1: a part's size sits with its other settings.
describe("the terminal's settings, in Terminal", () => {
  it("hold its own font: size, face, weight and spacing, and no bold of their own", async () => {
    await draw(TerminalSection);
    expect(rowTitles()).toEqual(
      expect.arrayContaining([
        "Own font for the terminal",
        "Terminal font size",
        "Terminal font",
        "Terminal font weight",
        "Terminal letter spacing",
        "Use WebGL renderer",
        "Scrollback",
      ]),
    );
    expect(screen.queryByRole("combobox", { name: /bold/i })).toBeNull();
    // The terminals this computer runs sit under the terminal's settings.
    expect(screen.getByRole("heading", { level: 2 }).textContent).toBe(
      "Terminal sessions",
    );
    expect(screen.getByRole("heading", { level: 1 }).textContent).toBe(
      "Terminal",
    );
  });

  it("show only the switch while the terminal follows the global font", async () => {
    usePreferencesStore.setState({ terminalFontOverride: false });
    await draw(TerminalSection);
    expect(
      screen.getByRole("switch", { name: "Own font for the terminal" }),
    ).toBeTruthy();
    expect(
      screen.queryByRole("combobox", { name: "Terminal font size" }),
    ).toBeNull();
  });
});

describe("the note that the font update turned the terminal's own font on", () => {
  const noticeWrites = () =>
    calls.filter(
      (c) =>
        c.cmd === "hylla_app_store_set" && c.args.key === "terminalFontNotice",
    );

  it("says what happened and how to undo it, and is cleared so it shows once", async () => {
    usePreferencesStore.setState({ terminalFontNotice: true });
    await draw(TerminalSection);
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
    await draw(TerminalSection);
    expect(screen.queryByRole("status", { name: /font update/i })).toBeNull();
    expect(noticeWrites()).toEqual([]);
  });
});

describe("a terminal font the terminal cannot draw", () => {
  it("is said beside the terminal's own font box, which names it", async () => {
    usePreferencesStore.setState({ terminalFontFamily: "No Such Font" });
    await draw(TerminalSection);
    const note = await screen.findByTestId("terminal-font-family-problem");
    expect(note.getAttribute("role")).toBe("alert");
    expect(note.textContent).toMatch(/can't use this font/);
    expect(note.textContent).toMatch(
      /No installed font is named "No Such Font"/,
    );
    const box = screen.getByRole("textbox", { name: "Terminal font" });
    expect(box.getAttribute("aria-describedby")).toBe(note.id);
    expect(box.getAttribute("aria-invalid")).toBe("true");
  });

  it("an installed font is said nowhere", async () => {
    usePreferencesStore.setState({
      terminalFontFamily: "IosevkaTerm Nerd Font Mono",
    });
    await draw(TerminalSection);
    await vi.waitFor(() =>
      expect(
        calls
          .filter((c) => c.cmd === "installed_font_family")
          .map((c) => c.args.name),
      ).toContain("IosevkaTerm Nerd Font Mono"),
    );
    await act(async () => {});
    expect(screen.queryByTestId("terminal-font-family-problem")).toBeNull();
  });
});

describe("the sidebar's and the board's own sizes, each in its own tab", () => {
  it("the sidebar's follows the global size until one is picked", async () => {
    await draw(SidebarSection);
    expect(
      screen.getByRole("combobox", { name: "Sidebar text size" }).textContent,
    ).toBe("Global, 11 px");
    expect(rowTitles()).toEqual([
      "Sidebar text size",
      "Show hidden files",
      "Git decorations",
      "Search matching",
    ]);
  });

  it("the board's shows its own size once picked", async () => {
    usePreferencesStore.setState({ surfaceFontSizes: { board: 14 } });
    await draw(BoardSection);
    expect(
      screen.getByRole("combobox", { name: "Board text size" }).textContent,
    ).toBe("14 px");
  });
});
