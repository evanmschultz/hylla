// @vitest-environment jsdom
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { EntryDetails } from "./EntryDetails";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const ITEM = {
  id: "hylla.work@main/comment/0192",
  author: "planner",
  sent_at: "2026-10-11T17:20:01Z",
  to: ["orch"],
  receipts: [
    { to: "orch", stage: "received" as const, at: "2026-10-11T17:20:05Z" },
  ],
};

function draw() {
  render(<EntryDetails item={ITEM} what="comment by planner" />);
  return screen.getByRole("button", {
    name: "Details of comment by planner",
  });
}

// Item 4 of card 2b257405: a details popover on every entry, opened by a
// hover, a tap or the keyboard, its values plain and copyable.
describe("an entry's details popover", () => {
  it("is a named button in the tab order that opens the details", () => {
    const button = draw();
    expect(button.tagName).toBe("BUTTON");
    expect(button.tabIndex).toBe(0);
    fireEvent.click(button);
    const note = screen.getByRole("dialog", {
      name: "Details of comment by planner",
    });
    const text = note.textContent ?? "";
    expect(text).toContain("Written by");
    expect(text).toContain("planner");
    expect(text).toContain("2026-10-11T17:20:01Z");
    expect(text).toContain("hylla.work@main/comment/0192");
    expect(text).toContain("Sent to");
    expect(text).toContain("Received");
  });

  it("says nothing about whom an entry reached when it named no one", () => {
    render(
      <EntryDetails
        item={{ id: "n1", author: "planner", sent_at: ITEM.sent_at, to: [] }}
        what="card by planner"
      />,
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Details of card by planner" }),
    );
    const text = screen.getByRole("dialog").textContent ?? "";
    expect(text).toContain("Written by");
    expect(text).not.toContain("Sent to");
    expect(text).not.toContain("No one");
  });

  it("opens on a mouse hover without taking focus", () => {
    const button = draw();
    fireEvent.pointerEnter(button, { pointerType: "mouse" });
    const note = screen.getByRole("dialog");
    expect(note.contains(document.activeElement)).toBe(false);
  });

  it("lets its text be selected, and copies a value with its own button", async () => {
    const writeText = vi.fn(() => Promise.resolve());
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
    fireEvent.click(draw());
    const note = screen.getByRole("dialog");
    expect(note.querySelector("[data-readable]")).not.toBeNull();
    await act(async () => {
      fireEvent.click(within(note).getByRole("button", { name: "Copy ID" }));
    });
    expect(writeText).toHaveBeenCalledWith("hylla.work@main/comment/0192");
    expect(within(note).getByText("Copied.")).toBeTruthy();
  });
});
