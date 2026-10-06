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
  invoke: async (_cmd: string, args: { name: string }) => {
    throw { kind: "not_installed", family: args.name };
  },
}));

import { loadTerminalFace } from "../lib/terminalFace";
import { TerminalFontAlert } from "./TerminalFontAlert";

afterEach(() => {
  cleanup();
});

describe("the terminal's own word on its font", () => {
  it("says it draws with a fallback, names the font and why, until dismissed", async () => {
    render(<TerminalFontAlert />);
    expect(screen.queryByRole("alert")).toBeNull();
    await act(async () => {
      await loadTerminalFace('"Missing Mono", monospace', "normal");
    });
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
});
