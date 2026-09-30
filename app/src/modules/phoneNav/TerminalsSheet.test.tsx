// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TerminalsSheet } from "./TerminalsSheet";

afterEach(cleanup);

const terminal = (id: number, title: string) => ({
  id,
  kind: "terminal" as const,
  spaceId: "s",
  title,
  customTitle: title,
  paneTree: { kind: "leaf" as const, id: id * 10 },
  activeLeafId: id * 10,
});

describe("the phone's terminal list", () => {
  it("lists this phone's terminals by name and the computer's beneath", () => {
    const onPick = vi.fn();
    const onOpenChange = vi.fn();
    render(
      <TerminalsSheet
        open
        onOpenChange={onOpenChange}
        terminals={[terminal(1, "shell"), terminal(2, "desktop 1")]}
        activeId={2}
        onPick={onPick}
        onNew={vi.fn()}
        computer={<section aria-label="computer list" />}
      />,
    );
    const here = screen.getByRole("region", { name: "Open on this phone" });
    expect(
      [...here.querySelectorAll("button")].map((b) => b.textContent),
    ).toEqual(["shell", "desktop 1"]);
    expect(
      screen
        .getByRole("button", { name: "desktop 1" })
        .getAttribute("aria-current"),
    ).toBe("page");
    expect(screen.getByLabelText("computer list")).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "shell" }));
    expect(onPick).toHaveBeenCalledWith(1);
    // Picking one takes the list away, so the terminal is what shows.
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });

  it("says so when none is open, and offers a new one", () => {
    const onNew = vi.fn();
    render(
      <TerminalsSheet
        open
        onOpenChange={() => {}}
        terminals={[]}
        activeId={0}
        onPick={() => {}}
        onNew={onNew}
        computer={null}
      />,
    );
    expect(screen.getByText("None yet.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "New terminal" }));
    expect(onNew).toHaveBeenCalledTimes(1);
  });
});
