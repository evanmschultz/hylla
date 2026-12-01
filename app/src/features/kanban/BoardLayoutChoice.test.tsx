// @vitest-environment jsdom

import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { BoardLayoutChoice } from "./BoardLayoutChoice";
import type { BoardLayout } from "./useBoardLayout";

afterEach(cleanup);

/** The choice as the page holds it, with each change recorded. */
function Held({ changes }: { changes: BoardLayout[] }) {
  const [value, setValue] = useState<BoardLayout>("board");
  return (
    <BoardLayoutChoice
      value={value}
      onChange={(next) => {
        changes.push(next);
        setValue(next);
      }}
    />
  );
}

const checked = () =>
  within(screen.getByRole("radiogroup", { name: "Layout" }))
    .getAllByRole("radio")
    .map((r) => `${r.textContent} ${r.getAttribute("aria-checked")}`);

describe("BoardLayoutChoice", () => {
  it("is one set of choices named Layout, Board marked chosen first", () => {
    render(<Held changes={[]} />);
    expect(checked()).toEqual(["Board true", "Flow false"]);
  });

  it("changes on a press, and a press on the chosen one keeps it", () => {
    const changes: BoardLayout[] = [];
    render(<Held changes={changes} />);
    fireEvent.click(screen.getByRole("radio", { name: "Flow" }));
    expect(checked()).toEqual(["Board false", "Flow true"]);
    fireEvent.click(screen.getByRole("radio", { name: "Flow" }));
    expect(checked()).toEqual(["Board false", "Flow true"]);
    fireEvent.click(screen.getByRole("radio", { name: "Board" }));
    expect(checked()).toEqual(["Board true", "Flow false"]);
    expect(changes).toEqual(["flow", "board"]);
  });

  it("moves between the choices with the arrow keys", async () => {
    render(<Held changes={[]} />);
    const board = screen.getByRole("radio", { name: "Board" });
    const flow = screen.getByRole("radio", { name: "Flow" });
    board.focus();
    fireEvent.keyDown(board, { key: "ArrowRight" });
    await waitFor(() => expect(document.activeElement).toBe(flow));
    fireEvent.keyDown(flow, { key: "ArrowLeft" });
    await waitFor(() => expect(document.activeElement).toBe(board));
  });

  it("takes Tab to the chosen one", async () => {
    render(<Held changes={[]} />);
    fireEvent.click(screen.getByRole("radio", { name: "Flow" }));
    (document.activeElement as HTMLElement | null)?.blur();
    // Tab lands on the group, which hands the focus to the chosen choice.
    screen.getByRole("radiogroup", { name: "Layout" }).focus();
    await waitFor(() =>
      expect(document.activeElement).toBe(
        screen.getByRole("radio", { name: "Flow" }),
      ),
    );
  });
});
