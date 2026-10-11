// @vitest-environment jsdom

import { act, cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { DesktopIpc, knowsNoFont } from "./terminalBoundary.test-support";

// The desktop host is the boundary: its lookup has its own tests against Core
// Text (src-tauri/src/modules/fonts.rs). This one knows no font at all.
new DesktopIpc().install().answer = knowsNoFont;

const { loadTerminalFace } = await import("./lib/terminalFace");
const { TerminalStack } = await import("./TerminalStack");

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
        onSplitSized={() => {}}
      />,
    );
    await act(async () => {
      await loadTerminalFace('"Missing Mono", monospace', "normal", "700");
    });
    const alert = within(container as HTMLElement).getByTestId(
      "terminal-font-alert",
    );
    expect(alert).toBe(screen.getByRole("alert"));
    expect(alert.textContent).toMatch(/Terminal font not loaded/);
  });
});
