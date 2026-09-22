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

    const detail = "Search it by meaning, not only by text.";
    expect(screen.queryByText(detail)).toBeNull();

    fireEvent.click(
      screen.getByRole("button", { name: "What can I do here?" }),
    );
    expect(screen.getByText(detail)).toBeTruthy();
  });
});
