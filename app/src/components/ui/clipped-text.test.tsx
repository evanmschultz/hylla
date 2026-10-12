// @vitest-environment jsdom

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ClippedText } from "./clipped-text";

/** jsdom lays nothing out: each span gets the widths a browser would draw. */
function drawnAt(box: number, words: number): void {
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(box);
  vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockReturnValue(words);
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("text cut to its box", () => {
  it("is plain text, with no stop in the tab order, where it fits", () => {
    drawnAt(200, 120);
    render(<ClippedText text="workspace" full="/work/workspace" />);
    const text = screen.getByText("workspace");
    expect(text.className).toContain("truncate");
    expect(text.hasAttribute("data-clipped")).toBe(false);
    expect(text.getAttribute("tabindex")).toBeNull();
  });

  it("ends in an ellipsis where cut, is all there for a screen reader, and shows whole on focus", async () => {
    drawnAt(60, 140);
    render(<ClippedText text="workspace" full="/work/workspace" />);
    const text = screen.getByText("workspace");
    // The ellipsis is the `truncate` class's `text-overflow: ellipsis`.
    expect(text.className).toContain("truncate");
    expect(text.hasAttribute("data-clipped")).toBe(true);
    expect(text.getAttribute("tabindex")).toBe("0");
    expect(text.textContent).toBe("workspace");
    act(() => text.focus());
    expect((await screen.findByRole("tooltip")).textContent).toBe(
      "/work/workspace",
    );
  });

  it("stays shown while its box scrolls under the focus, and goes on Escape", async () => {
    drawnAt(60, 140);
    render(
      <div data-testid="box">
        <ClippedText text="workspace" full="/work/workspace" />
      </div>,
    );
    const text = screen.getByText("workspace");
    act(() => text.focus());
    await screen.findByRole("tooltip");
    // Focus scrolls a cut word in a scrolled box into view.
    fireEvent.scroll(screen.getByTestId("box"));
    expect(screen.queryByRole("tooltip")).not.toBeNull();
    fireEvent.keyDown(document.activeElement ?? document.body, {
      key: "Escape",
    });
    await waitFor(() => expect(screen.queryByRole("tooltip")).toBeNull());
    expect(document.activeElement).toBe(text);
  });
});
