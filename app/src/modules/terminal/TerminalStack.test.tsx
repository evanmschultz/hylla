// @vitest-environment jsdom

import { act, cleanup, render, screen, within } from "@testing-library/react";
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

import { loadTerminalFace } from "./lib/terminalFace";
import { TerminalStack } from "./TerminalStack";

afterEach(() => {
  cleanup();
});

describe("the terminal surface", () => {
  it("says there when its font cannot be drawn", async () => {
    const { container } = render(
      <TerminalStack
        tabs={[]}
        activeId={0}
        registerHandle={() => {}}
        onSearchReady={() => {}}
        onCwd={() => {}}
        onExit={() => {}}
        onFocusLeaf={() => {}}
      />,
    );
    await act(async () => {
      await loadTerminalFace('"Missing Mono", monospace', "normal");
    });
    const alert = within(container as HTMLElement).getByTestId(
      "terminal-font-alert",
    );
    expect(alert).toBe(screen.getByRole("alert"));
    expect(alert.textContent).toMatch(/Terminal font not loaded/);
  });
});
