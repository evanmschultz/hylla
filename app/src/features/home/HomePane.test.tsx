// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { HomePane } from "./HomePane";

afterEach(cleanup);

describe("HomePane", () => {
  it("names the app and runs each action from its own button", () => {
    const onOpenGraph = vi.fn();
    const onOpenTerminal = vi.fn();
    render(
      <HomePane onOpenGraph={onOpenGraph} onOpenTerminal={onOpenTerminal} />,
    );

    expect(
      screen.getByRole("heading", { level: 1, name: "Hylla" }),
    ).toBeTruthy();

    fireEvent.click(screen.getByRole("button", { name: "Open the graph" }));
    expect(onOpenGraph).toHaveBeenCalledTimes(1);
    expect(onOpenTerminal).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Open a terminal" }));
    expect(onOpenTerminal).toHaveBeenCalledTimes(1);
  });

  /**
   * Rule Zero's progressive disclosure: the detail must be ABSENT until asked
   * for, not merely visually quiet. Asserting both states keeps a trigger that
   * silently stopped expanding from reading as a pass.
   */
  it("keeps the detail closed until the disclosure is opened", () => {
    render(<HomePane onOpenGraph={vi.fn()} onOpenTerminal={vi.fn()} />);

    const detail = screen.getByText("Search it by meaning, not only by text.");
    expect(detail.closest("[hidden]")).not.toBeNull();

    // Its words open it, not only its arrow (DL-564).
    fireEvent.click(screen.getByText("What can I do here?"));
    expect(detail.closest("[hidden]")).toBeNull();
    expect(
      screen
        .getByRole("button", { name: "Hide what can I do here?" })
        .getAttribute("aria-expanded"),
    ).toBe("true");
  });
});
