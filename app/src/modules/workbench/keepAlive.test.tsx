// @vitest-environment jsdom

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { useEffect, useState } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { KeptView, ViewSlot } from "./keepAlive";

afterEach(cleanup);

let mounts = 0;

/** Stands in for the board: typed text and a mount count are its state. */
function Draft() {
  const [text, setText] = useState("");
  useEffect(() => {
    mounts += 1;
  }, []);
  return (
    <textarea
      aria-label="answer"
      value={text}
      onChange={(e) => setText(e.target.value)}
    />
  );
}

function Shell({ where }: { where: "sidebar" | "main" | "hidden" }) {
  return (
    <>
      <aside data-testid="sidebar">
        {where === "sidebar" ? <ViewSlot id="board" /> : null}
      </aside>
      <main data-testid="main">
        {where === "main" ? <ViewSlot id="board" /> : null}
      </main>
      <KeptView id="board">
        <Draft />
      </KeptView>
    </>
  );
}

describe("a kept view", () => {
  it("moves between places without remounting or losing what was typed", () => {
    mounts = 0;
    const { rerender } = render(<Shell where="sidebar" />);
    const answer = screen.getByLabelText("answer");
    fireEvent.change(answer, { target: { value: "half an answer" } });
    expect(screen.getByTestId("sidebar").contains(answer)).toBe(true);

    act(() => rerender(<Shell where="main" />));
    const moved = screen.getByLabelText("answer");
    expect(moved).toBe(answer);
    expect(screen.getByTestId("main").contains(moved)).toBe(true);
    expect(screen.getByTestId("sidebar").contains(moved)).toBe(false);
    expect((moved as HTMLTextAreaElement).value).toBe("half an answer");

    act(() => rerender(<Shell where="sidebar" />));
    expect(screen.getByTestId("sidebar").contains(answer)).toBe(true);
    expect(mounts).toBe(1);
  });

  it("stays mounted while no place shows it, and comes back as it was", () => {
    mounts = 0;
    const { rerender } = render(<Shell where="main" />);
    fireEvent.change(screen.getByLabelText("answer"), {
      target: { value: "kept" },
    });
    act(() => rerender(<Shell where="hidden" />));
    expect(screen.queryByLabelText("answer")).toBeNull();
    act(() => rerender(<Shell where="main" />));
    expect((screen.getByLabelText("answer") as HTMLTextAreaElement).value).toBe(
      "kept",
    );
    expect(mounts).toBe(1);
  });
});
