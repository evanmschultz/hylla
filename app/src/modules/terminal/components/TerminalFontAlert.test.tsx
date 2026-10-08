// @vitest-environment jsdom

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

// The desktop host is the boundary: its lookup has its own tests against Core
// Text (src-tauri/src/modules/fonts.rs). This one knows no font at all.
vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args: { name: string }) => {
    if (cmd === "installed_font_family") {
      throw { kind: "not_installed", family: args.name };
    }
    return null;
  },
}));
vi.mock("@tauri-apps/api/event", () => ({
  emit: async () => {},
  listen: async () => () => {},
}));

import { usePreferencesStore } from "@/modules/settings/preferences";
import { loadTerminalFace } from "../lib/terminalFace";
import { TerminalFontAlert } from "./TerminalFontAlert";

afterEach(() => {
  cleanup();
});

async function refuse(font: string) {
  await act(async () => {
    await loadTerminalFace(`"${font}", monospace`, "normal");
  });
}

describe("the terminal's own word on its font", () => {
  it("says it draws with a fallback, names the font and why, until dismissed", async () => {
    render(<TerminalFontAlert />);
    expect(screen.queryByRole("alert")).toBeNull();
    await refuse("Missing Mono");
    const alert = screen.getByRole("alert");
    expect(alert.getAttribute("data-tone")).toBe("error");
    expect(alert.textContent).toMatch(/Terminal font not loaded/);
    expect(alert.textContent).toMatch(/"Missing Mono"/);
    expect(alert.textContent).toMatch(/fallback font/);
    expect(alert.textContent).toMatch(
      /Reason: no installed font is named "Missing Mono"/,
    );
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it.each([
    {
      setting: "Own font on, Terminal font filled",
      prefs: { terminalFontOverride: true, terminalFontFamily: "Own Missing" },
      box: "Terminal font",
    },
    {
      setting: "Own font off",
      prefs: { terminalFontOverride: false, terminalFontFamily: "Own Missing" },
      box: "Code font",
    },
    {
      setting: "Own font on, Terminal font blank",
      prefs: { terminalFontOverride: true, terminalFontFamily: " " },
      box: "Code font",
    },
  ])("with $setting, names the $box box", async ({ prefs, box }) => {
    usePreferencesStore.setState(prefs);
    render(<TerminalFontAlert />);
    // A font per case: a dismissed font stays hidden.
    await refuse(`Missing ${box} ${prefs.terminalFontOverride}`);
    const text = screen.getByRole("alert").textContent ?? "";
    expect(text).toMatch(`Change it in Settings, General, ${box}.`);
    const other = box === "Code font" ? "Terminal font" : "Code font";
    expect(text).not.toMatch(`General, ${other}`);
  });
});
