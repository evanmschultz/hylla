// @vitest-environment jsdom

import { loadAppDesign } from "@/styles/tailwindDesign";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import {
  MentionList,
  mentionMatches,
  mentionQuery,
  opensMention,
} from "./MentionPicker";

afterEach(cleanup);

describe("a typed mention's boundaries", () => {
  it.each([
    ["", "@", 1, true],
    ["ab", "a@b", 2, false],
    ["ab", "@abc", 1, false],
    ["ab", "@b", 1, false],
    ["ab", "a@c", 2, false],
    ["", "x", 1, false],
    ["", "@", 0, false],
    ["", "@", -1, false],
    ["", "@", 2, false],
    ["ab ", "ab @", 4, true],
    ["ab cd", "ab @cd", 4, true],
    ["a ", "b @", 3, false],
  ])("%j → %j at %i opens: %s", (prev, next, caret, expected) => {
    expect(opensMention(prev, next, caret)).toBe(expected);
  });

  it.each([
    ["@", 0, 1, ""],
    ["@a_Z.9-", 0, 7, "a_Z.9-"],
    ["x@plan rest", 1, 6, "plan"],
    ["xplan", 0, 5, null],
    ["@plan", 0, 0, null],
    ["x@plan", 1, 1, null],
    ["@ plan", 0, 6, null],
    ["@plan ", 0, 6, null],
    ["@pl/an", 0, 6, null],
  ])("%j from %i to %i has query %j", (text, at, caret, expected) => {
    expect(mentionQuery(text, at, caret)).toBe(expected);
  });
});

describe("mention match order", () => {
  const choices = [
    "xplan",
    "alias-only",
    "plan-b",
    "unrelated",
    "plan-a",
    "yplan",
  ];
  const aliases = { "old-plan": "alias-only", "alias-only": "alias-only" };

  it("puts prefixes before contained names before old names, retaining offered order within each rank", () => {
    expect(mentionMatches(choices, aliases, "PLAN")).toEqual([
      "plan-b",
      "plan-a",
      "xplan",
      "yplan",
      "alias-only",
    ]);
  });

  it("keeps every offered name in order for an empty query", () => {
    expect(mentionMatches(choices, aliases, "")).toEqual(choices);
  });
});

describe("the mention list's keyboard ownership", () => {
  let compile: (token: string) => string | null;
  beforeAll(async () => {
    const design = await loadAppDesign();
    compile = (token) => design.candidatesToCss([token])[0];
  }, 60_000);

  it.each([
    true,
    false,
  ])("compiles target size and selected colors for phone=%s", (phone) => {
    render(
      <MentionList
        id="sizes"
        names={["first"]}
        active={0}
        phone={phone}
        listMax={null}
        onPick={() => {}}
      />,
    );
    const row = screen.getByRole("option");
    const css = [...row.classList]
      .map((token) => compile(token) ?? "")
      .join("\n");
    expect(css).toContain(
      `min-height: calc(var(--spacing) * ${phone ? 12 : 9})`,
    );
    expect(css).toContain("background-color: var(--accent)");
    expect(css).toContain("color: var(--accent-foreground)");
    expect(css).toContain('[aria-selected="true"]');
  });

  it("tolerates an active row removed as the offered names change", () => {
    const { rerender } = render(
      <MentionList
        id="removed"
        names={["first"]}
        active={0}
        phone={true}
        listMax={null}
        onPick={() => {}}
      />,
    );
    expect(() =>
      rerender(
        <MentionList
          id="removed"
          names={[]}
          active={-1}
          phone={true}
          listMax={null}
          onPick={() => {}}
        />,
      ),
    ).not.toThrow();
    expect(screen.queryAllByRole("option")).toEqual([]);
  });

  it.each([
    null,
    120,
  ])("marks only the active row and applies the declared height %s", (listMax) => {
    render(
      <MentionList
        id="mentions"
        names={["first", "second"]}
        active={1}
        phone={true}
        listMax={listMax}
        onPick={() => {}}
      />,
    );
    const rows = screen.getAllByRole("option");
    expect(rows.map((row) => row.getAttribute("aria-selected"))).toEqual([
      "false",
      "true",
    ]);
    expect(rows.map((row) => row.tabIndex)).toEqual([-1, -1]);
    expect(screen.getByRole("listbox").style.maxHeight).toBe(
      listMax === null ? "" : "min(18rem, 120px)",
    );
  });
});

// The row stays on the page here, as `onPick` is only noted. A click on a row
// the pick took away reaches no React listener, so it could not show that one
// tap picks once.
describe("a finger on a row of the mention list", () => {
  const finger = { pointerType: "touch", pointerId: 1, isPrimary: true };
  const start = { clientX: 20, clientY: 20 };

  afterEach(() => vi.restoreAllMocks());

  function row() {
    const onPick = vi.fn();
    render(
      <MentionList
        id="touch"
        names={["first", "second"]}
        active={0}
        phone={true}
        listMax={null}
        onPick={onPick}
      />,
    );
    return { onPick, second: screen.getByRole("option", { name: "second" }) };
  }

  /** The lift's `touchend`, and whether its default was left uncancelled. */
  const liftEnds = (el: HTMLElement) =>
    fireEvent.touchEnd(el, { touches: [], changedTouches: [start] });

  it("picks on the lift, with no click, and cancels the lift's default", () => {
    const { onPick, second } = row();
    fireEvent.pointerDown(second, { ...finger, ...start });
    expect(onPick).not.toHaveBeenCalled();
    fireEvent.pointerUp(second, { ...finger, ...start });
    expect(onPick.mock.calls).toEqual([["second"]]);
    expect(liftEnds(second)).toBe(false);
  });

  it.each([
    0, 400, 999,
  ])("ignores the click WebKit sends %i ms after the lift", (late) => {
    const clock = vi.spyOn(performance, "now").mockReturnValue(5_000);
    const { onPick, second } = row();
    fireEvent.pointerDown(second, { ...finger, ...start });
    fireEvent.pointerUp(second, { ...finger, ...start });
    clock.mockReturnValue(5_000 + late);
    fireEvent.click(second);
    expect(second.isConnected).toBe(true);
    expect(onPick).toHaveBeenCalledTimes(1);
  });

  it("takes a click a full second after the lift as a new activation", () => {
    const clock = vi.spyOn(performance, "now").mockReturnValue(5_000);
    const { onPick, second } = row();
    fireEvent.pointerDown(second, { ...finger, ...start });
    fireEvent.pointerUp(second, { ...finger, ...start });
    clock.mockReturnValue(6_000);
    fireEvent.click(second);
    expect(onPick).toHaveBeenCalledTimes(2);
  });

  it("ignores only one click for one lift", () => {
    const { onPick, second } = row();
    fireEvent.pointerDown(second, { ...finger, ...start });
    fireEvent.pointerUp(second, { ...finger, ...start });
    fireEvent.click(second);
    fireEvent.click(second);
    expect(onPick).toHaveBeenCalledTimes(2);
  });

  it.each([
    ["a move past the slop that comes back", 0, 11, 0, 0],
    ["a lift past the slop with no move seen", null, null, 0, 11],
    ["a diagonal past the slop", 8, 8, 8, 8],
  ])("does not pick on %s, and leaves the scroll its default", (_, mx, my, ux, uy) => {
    const { onPick, second } = row();
    fireEvent.pointerDown(second, { ...finger, ...start });
    if (mx !== null && my !== null)
      fireEvent.pointerMove(second, {
        ...finger,
        clientX: start.clientX + mx,
        clientY: start.clientY + my,
      });
    fireEvent.pointerUp(second, {
      ...finger,
      clientX: start.clientX + ux,
      clientY: start.clientY + uy,
    });
    expect(onPick).not.toHaveBeenCalled();
    expect(liftEnds(second)).toBe(true);
  });

  it.each([
    ["straight", 0, 10],
    ["diagonal", 6, 8],
  ])("picks when a finger drifts exactly the slop, %s", (_, dx, dy) => {
    const { onPick, second } = row();
    const drifted = {
      clientX: start.clientX + dx,
      clientY: start.clientY + dy,
    };
    fireEvent.pointerDown(second, { ...finger, ...start });
    fireEvent.pointerMove(second, { ...finger, ...drifted });
    fireEvent.pointerUp(second, { ...finger, ...drifted });
    expect(onPick).toHaveBeenCalledTimes(1);
  });

  it("does not pick after a cancel, and a later click still acts", () => {
    const { onPick, second } = row();
    fireEvent.pointerDown(second, { ...finger, ...start });
    fireEvent.pointerCancel(second, { ...finger, ...start });
    fireEvent.pointerUp(second, { ...finger, ...start });
    expect(onPick).not.toHaveBeenCalled();
    expect(liftEnds(second)).toBe(true);
    fireEvent.click(second);
    expect(onPick).toHaveBeenCalledTimes(1);
  });

  it("is not moved or lifted by a second finger", () => {
    const { onPick, second } = row();
    const other = { ...finger, pointerId: 2, isPrimary: false };
    fireEvent.pointerDown(second, { ...finger, ...start });
    fireEvent.pointerMove(second, { ...other, clientX: 90, clientY: 90 });
    fireEvent.pointerUp(second, { ...finger, ...start });
    expect(onPick).toHaveBeenCalledTimes(1);
  });

  it("does not pick when a different finger lifts", () => {
    const { onPick, second } = row();
    fireEvent.pointerDown(second, { ...finger, ...start });
    fireEvent.pointerUp(second, { ...finger, pointerId: 2, ...start });
    expect(onPick).not.toHaveBeenCalled();
  });

  it("treats a pen as a finger", () => {
    const { onPick, second } = row();
    const pen = { ...finger, pointerType: "pen" };
    fireEvent.pointerDown(second, { ...pen, ...start });
    fireEvent.pointerUp(second, { ...pen, ...start });
    expect(onPick).toHaveBeenCalledTimes(1);
  });

  it("leaves a mouse to its click, so it picks once", () => {
    const { onPick, second } = row();
    const mouse = { ...finger, pointerType: "mouse" };
    fireEvent.pointerDown(second, { ...mouse, ...start });
    fireEvent.pointerUp(second, { ...mouse, ...start });
    expect(onPick).not.toHaveBeenCalled();
    fireEvent.click(second);
    expect(onPick).toHaveBeenCalledTimes(1);
  });

  it("picks on a click no pointer made, as a screen reader's activation", () => {
    const { onPick, second } = row();
    fireEvent.click(second);
    expect(onPick.mock.calls).toEqual([["second"]]);
  });
});
