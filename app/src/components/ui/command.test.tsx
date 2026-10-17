// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { CommandDialog } from "./command";

afterEach(cleanup);

describe("CommandDialog", () => {
  it("is in the accessibility tree only while it is open", () => {
    const view = render(
      <CommandDialog
        open={false}
        title="Command Palette"
        description="Run a command, switch theme, or search your workspace."
      >
        <p>items</p>
      </CommandDialog>,
    );
    // Closed, a screen reader finds nothing of it: no title, no words.
    expect(screen.queryByText("Command Palette")).toBeNull();
    expect(
      screen.queryByText(
        "Run a command, switch theme, or search your workspace.",
      ),
    ).toBeNull();
    view.rerender(
      <CommandDialog
        open
        title="Command Palette"
        description="Run a command, switch theme, or search your workspace."
      >
        <p>items</p>
      </CommandDialog>,
    );
    const dialog = screen.getByRole("dialog", { name: "Command Palette" });
    expect(dialog.getAttribute("aria-describedby")).not.toBeNull();
    expect(
      screen.getByText("Run a command, switch theme, or search your workspace.")
        .id,
    ).toBe(dialog.getAttribute("aria-describedby"));
  });
});
