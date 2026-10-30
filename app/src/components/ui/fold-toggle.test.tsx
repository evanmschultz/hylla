// @vitest-environment jsdom

import ArrowDown01Icon from "@hugeicons/core-free-icons/ArrowDown01Icon";
import ArrowUp01Icon from "@hugeicons/core-free-icons/ArrowUp01Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FoldToggle } from "./fold-toggle";

afterEach(cleanup);

/** The arrow's own drawing, to tell up from down by what is drawn. */
const drawn = (icon: typeof ArrowUp01Icon) =>
  renderToStaticMarkup(<HugeiconsIcon icon={icon} />).match(/ d="[^"]+"/)?.[0];

describe("the one fold arrow (DL-546 item 1)", () => {
  it.each([
    // A part at the top folds up and comes back down.
    ["top", false, "Hide header", ArrowUp01Icon],
    ["top", true, "Show header", ArrowDown01Icon],
    // A part pinned at the bottom folds down and comes back up.
    ["bottom", false, "Hide header", ArrowDown01Icon],
    ["bottom", true, "Show header", ArrowUp01Icon],
  ] as const)("at the %s, folded %s, is named %j and points the way the part moves", (foldsTo, folded, name, icon) => {
    render(
      <FoldToggle
        folded={folded}
        onToggle={vi.fn()}
        what="header"
        foldsTo={foldsTo}
      />,
    );
    // The two drawings differ, so the check below can tell them apart.
    expect(drawn(ArrowUp01Icon)).not.toBe(drawn(ArrowDown01Icon));
    const arrow = screen.getByRole("button", { name });
    expect(arrow.getAttribute("title")).toBe(name);
    expect(arrow.textContent).toBe("");
    expect(arrow.innerHTML).toContain(drawn(icon));
  });

  it.each([
    [false, "Move, hide Move keys", ArrowUp01Icon],
    [true, "Move, show Move keys", ArrowDown01Icon],
  ] as const)("with a word, folded %s, shows it and is named %j, the word first", (folded, name, icon) => {
    render(
      <FoldToggle
        folded={folded}
        onToggle={vi.fn()}
        what="Move keys"
        label="Move"
      />,
    );
    const toggle = screen.getByRole("button", { name });
    // The word on it is part of its name, as a spoken command needs.
    expect(toggle.textContent).toBe("Move");
    expect(toggle.innerHTML).toContain(drawn(icon));
    expect(toggle.getAttribute("data-size")).toBe("touch");
  });

  it.each([
    [false, "Fn, hide Function keys"],
    [true, "Fn, show Function keys"],
  ] as const)("with a shortened word, folded %s, is named %j, the word first", (folded, name) => {
    render(
      <FoldToggle
        folded={folded}
        onToggle={vi.fn()}
        what="Function keys"
        label="Fn"
      />,
    );
    // WCAG 2.5.3: "Fn" said aloud must reach the button showing it.
    const toggle = screen.getByRole("button", { name });
    expect(toggle.textContent).toBe("Fn");
    expect(toggle.getAttribute("title")).toBe(name);
  });

  it.each([
    [false, "true"],
    [true, "false"],
  ] as const)("folded %s, says the part is expanded %s", (folded, expanded) => {
    render(<FoldToggle folded={folded} onToggle={vi.fn()} what="comment" />);
    // The state is said as a state, not only in the changing name.
    expect(screen.getByRole("button").getAttribute("aria-expanded")).toBe(
      expanded,
    );
  });

  it("draws no disc for an open part, and keeps one for the open word of a row", () => {
    render(
      <>
        <FoldToggle folded={false} onToggle={vi.fn()} what="comment" />
        <FoldToggle
          folded={false}
          onToggle={vi.fn()}
          what="Move keys"
          label="Move"
        />
      </>,
    );
    const arrow = screen.getByRole("button", { name: "Hide comment" });
    expect(arrow.className).toContain("aria-expanded:bg-transparent");
    expect(arrow.className).not.toContain("aria-expanded:bg-muted");
    const word = screen.getByRole("button", { name: "Move, hide Move keys" });
    expect(word.className).toContain("aria-expanded:bg-muted");
  });

  it("folds on a press that never takes focus from the text being typed", () => {
    const onToggle = vi.fn();
    render(
      <>
        <textarea aria-label="Typing" />
        <FoldToggle folded={false} onToggle={onToggle} what="comment box" />
      </>,
    );
    const box = screen.getByLabelText("Typing");
    box.focus();
    const arrow = screen.getByRole("button", { name: "Hide comment box" });
    expect(fireEvent.mouseDown(arrow)).toBe(false);
    fireEvent.click(arrow);
    expect(onToggle).toHaveBeenCalledTimes(1);
    expect(document.activeElement).toBe(box);
  });
});
