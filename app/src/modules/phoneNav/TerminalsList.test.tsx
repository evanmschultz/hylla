// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Tab } from "@/modules/tabs/lib/useTabs";
import { TerminalsList } from "./TerminalsList";

afterEach(cleanup);

const terminal = (id: number, title: string) =>
  ({
    id,
    kind: "terminal",
    spaceId: "s",
    title,
    customTitle: title,
    paneTree: { kind: "leaf", id: id * 10 },
    activeLeafId: id * 10,
  }) as Tab;

describe("the phone's terminal list", () => {
  it("lists this phone's terminals by name and marks the open one", () => {
    const onPick = vi.fn();
    render(
      <TerminalsList
        terminals={[terminal(1, "shell"), terminal(2, "desktop 1")]}
        activeId={2}
        onPick={onPick}
        onNew={vi.fn()}
        desktop={null}
      />,
    );
    expect(screen.getByRole("heading", { name: "Terminals" })).toBeTruthy();
    const here = screen.getByRole("region", { name: "Open on this phone" });
    expect(
      [...here.querySelectorAll("button")].map((b) => b.textContent),
    ).toEqual(["shell", "desktop 1"]);
    expect(
      screen
        .getByRole("button", { name: "desktop 1" })
        .getAttribute("aria-current"),
    ).toBe("page");

    fireEvent.click(screen.getByRole("button", { name: "shell" }));
    expect(onPick).toHaveBeenCalledWith(1);
  });

  it("says so when none is open, and offers a new one", () => {
    const onNew = vi.fn();
    render(
      <TerminalsList
        terminals={[]}
        activeId={0}
        onPick={() => {}}
        onNew={onNew}
        desktop={null}
      />,
    );
    expect(screen.getByText("None yet.")).toBeTruthy();
    const button = screen.getByRole("button", { name: "New terminal" });
    // The word on screen is inside the name a screen reader says.
    expect(button.textContent).toBe("New");
    fireEvent.click(button);
    expect(onNew).toHaveBeenCalledTimes(1);
  });
});
