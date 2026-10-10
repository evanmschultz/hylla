// @vitest-environment jsdom
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { InfoTip } from "./info-tip";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

const NOTE = "Every part uses the same font and size.";

function draw() {
  render(<InfoTip label="About fonts">{NOTE}</InfoTip>);
  return screen.getByRole("button", { name: "About fonts" });
}

// DL-609 item 4: a circled "i" whose note shows on hover or tap, and from the
// keyboard and a screen reader too (Rule Zero 2).
describe("the info button", () => {
  it("is a named button that says whether its note is open", () => {
    const button = draw();
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByText(NOTE)).toBeNull();
  });

  it("a tap or click shows the note, and another hides it", () => {
    const button = draw();
    fireEvent.click(button);
    expect(screen.getByRole("dialog").textContent).toContain(NOTE);
    // The note is named as its button is, so a screen reader says what it is.
    expect(screen.getByRole("dialog", { name: "About fonts" })).toBeTruthy();
    expect(button.getAttribute("aria-expanded")).toBe("true");
    fireEvent.click(button);
    expect(screen.queryByText(NOTE)).toBeNull();
  });

  // A native button: Enter and Space press it, as a click.
  it("is a native button in the tab order, and Escape closes it back on the button", async () => {
    const button = draw();
    expect(button.tagName).toBe("BUTTON");
    expect(button.getAttribute("type")).toBe("button");
    expect(button.tabIndex).toBe(0);
    button.focus();
    fireEvent.click(button);
    const note = screen.getByRole("dialog");
    // Opened on purpose, the note takes focus so a screen reader reads it.
    expect(note.contains(document.activeElement)).toBe(true);
    fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
    expect(screen.queryByText(NOTE)).toBeNull();
    // Radix hands focus back a task after the note unmounts.
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });
    expect(document.activeElement).toBe(button);
  });

  it("a mouse over it shows the note without taking focus; leaving hides it", () => {
    vi.useFakeTimers();
    const button = draw();
    fireEvent.pointerEnter(button, { pointerType: "mouse" });
    expect(screen.getByRole("dialog").textContent).toContain(NOTE);
    expect(document.activeElement).not.toBe(screen.getByRole("dialog"));
    fireEvent.pointerLeave(button, { pointerType: "mouse" });
    act(() => {
      vi.advanceTimersByTime(1000);
    });
    expect(screen.queryByText(NOTE)).toBeNull();
  });

  it("a mouse may move onto the note without it closing", () => {
    vi.useFakeTimers();
    const button = draw();
    fireEvent.pointerEnter(button, { pointerType: "mouse" });
    fireEvent.pointerLeave(button, { pointerType: "mouse" });
    fireEvent.pointerEnter(screen.getByRole("dialog"), {
      pointerType: "mouse",
    });
    act(() => {
      vi.advanceTimersByTime(1000);
    });
    expect(screen.getByRole("dialog").textContent).toContain(NOTE);
  });

  it("a click on a note the mouse opened keeps it open", () => {
    vi.useFakeTimers();
    const button = draw();
    fireEvent.pointerEnter(button, { pointerType: "mouse" });
    fireEvent.click(button);
    fireEvent.pointerLeave(button, { pointerType: "mouse" });
    act(() => {
      vi.advanceTimersByTime(1000);
    });
    expect(screen.getByRole("dialog").textContent).toContain(NOTE);
  });

  it("a finger touching it is a tap, never a hover", () => {
    const button = draw();
    fireEvent.pointerEnter(button, { pointerType: "touch" });
    expect(screen.queryByText(NOTE)).toBeNull();
  });
});
