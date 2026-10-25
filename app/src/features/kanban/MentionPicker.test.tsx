// @vitest-environment jsdom

import { loadAppDesign } from "@/styles/tailwindDesign";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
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
