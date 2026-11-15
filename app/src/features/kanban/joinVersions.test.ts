import type { LinkRequest } from "@/lib/hylla";
import { describe, expect, it } from "vitest";
import type { Content } from "./boardDraftMeta";
import { joinable, joinVersions } from "./joinVersions";

const card = (key: string, id: string): LinkRequest => ({
  key,
  target: { kind: "card", id },
});
const content = (
  text: string,
  links: LinkRequest[] = [],
  to: string[] = [],
): Content => ({ text, to, links });

/** "Put both in this box": the board's version, a blank line, the box's. */
describe("joinVersions", () => {
  it("puts the board's text first, one blank line, then the box's, and keeps the box's To", () => {
    expect(
      joinVersions(
        content("The board's words", [], ["planner"]),
        content("The box's words", [], ["fe"]),
      ),
    ).toEqual(content("The board's words\n\nThe box's words", [], ["fe"]));
  });

  it("with no links on either side, holds no links", () => {
    expect(joinVersions(content("A"), content("B")).links).toEqual([]);
  });

  it("keeps one link where both use the same key for the same target", () => {
    const link = card("r1", "card-1");
    expect(
      joinVersions(
        content("See [Plan](./ref/r1)", [link]),
        content("Also [Plan](./ref/r1)", [{ ...link }]),
      ),
    ).toEqual(content("See [Plan](./ref/r1)\n\nAlso [Plan](./ref/r1)", [link]));
  });

  it("renames the board's key where the same key points elsewhere, in its text and its entry", () => {
    const joined = joinVersions(
      content("See [Old](./ref/r1) and [Old](./ref/r1)", [card("r1", "old")]),
      content("See [New](./ref/r1) and [Two](./ref/r2)", [
        card("r1", "new"),
        card("r2", "two"),
      ]),
    );
    expect(joined).toEqual(
      content(
        "See [Old](./ref/r3) and [Old](./ref/r3)\n\nSee [New](./ref/r1) and [Two](./ref/r2)",
        [card("r3", "old"), card("r1", "new"), card("r2", "two")],
      ),
    );
  });

  it("keeps the board's links whose keys the box does not use", () => {
    expect(
      joinVersions(
        content("[A](./ref/a)", [card("a", "card-a")]),
        content("[B](./ref/b)", [card("b", "card-b")]),
      ).links,
    ).toEqual([card("a", "card-a"), card("b", "card-b")]);
  });

  it("treats a target with its fields in another order as the same target", () => {
    const board: LinkRequest = {
      key: "f",
      target: { kind: "file", path: "a.rs", lines: { start: 1, end: 2 } },
    };
    const box: LinkRequest = {
      key: "f",
      target: { lines: { end: 2, start: 1 }, path: "a.rs", kind: "file" },
    };
    expect(
      joinVersions(content("[a](./ref/f)", [board]), content("x", [box])).links,
    ).toEqual([box]);
  });

  for (const [what, board, box, text] of [
    ["the board's text empty", "", "The box's words", "The box's words"],
    ["the box's text empty", "The board's words", "", "The board's words"],
    ["both empty", "", "", ""],
    ["one side only spaces", "  \n ", "The box's words", "The box's words"],
  ] as const) {
    it(`with ${what}, adds no leading or trailing blank line`, () => {
      expect(joinVersions(content(board), content(box)).text).toBe(text);
    });
  }

  // Nothing typed is dropped at the seam: spaces, blank lines and an indented
  // block stay as they were, with the blank line between the two versions.
  it("keeps each version byte for byte around the seam", () => {
    const board = "The board's words\n\n    indented code\n\n";
    const box = "\n\n    more code\nThe box's words  ";
    expect(joinVersions(content(board), content(box)).text).toBe(
      `${board}\n\n${box}`,
    );
  });

  it("keeps the links of a side with no text", () => {
    expect(
      joinVersions(content("", [card("a", "card-a")]), content("Words")),
    ).toEqual(content("Words", [card("a", "card-a")]));
  });

  it("renames a clashing key and leaves a longer key that starts the same", () => {
    const joined = joinVersions(
      content("A [real](./ref/r1) link and [another](./ref/r10).", [
        card("r1", "old"),
        card("r10", "ten"),
      ]),
      content("The box's [own](./ref/r1).", [card("r1", "new")]),
    );
    expect(joined.text).toBe(
      "A [real](./ref/r2) link and [another](./ref/r10).\n\nThe box's [own](./ref/r1).",
    );
    expect(joined.links).toEqual([
      card("r2", "old"),
      card("r10", "ten"),
      card("r1", "new"),
    ]);
  });
});

/**
 * The join renames a key by its bytes, so it is offered only for a board
 * version whose every use of a link key is the plain link the box writes,
 * outside anything that may be code. Any other use may be the person's
 * literal words, or a link this code cannot rename.
 */
describe("joinable", () => {
  const withLink = (text: string) => content(text, [card("r1", "old")]);

  it.each([
    ["no links at all", content("Plain words, `code` and all.")],
    ["a plain link", withLink("See [the plan](./ref/r1).")],
    [
      "a plain link, with code elsewhere that does not name the key",
      withLink(
        "Run `cargo test`.\n\nSee [the plan](./ref/r1).\n\n    indented",
      ),
    ],
    [
      "a plain link after a closed fence",
      withLink("```\nlet x = 1;\n```\n\nSee [the plan](./ref/r1)."),
    ],
  ])("offers the join for %s", (_, board) => {
    expect(joinable(board)).toBe(true);
  });

  it.each([
    [
      "the key in an indented code block",
      "Like this:\n\n    [sample](./ref/r1)",
    ],
    ["the key in a tab-indented block", "Like this:\n\n\t[sample](./ref/r1)"],
    ["the key in a code span", "Write `[sample](./ref/r1)` to link."],
    [
      "the key after a backtick in the same paragraph",
      "A ` stray tick, then [the plan](./ref/r1).",
    ],
    ["the key in a fence", "```\n[sample](./ref/r1)\n```"],
    ["the key in an indented tilde fence", "  ~~~\n[sample](./ref/r1)\n  ~~~"],
    ["the key in a fence never closed", "~~~\ntext\n\n[sample](./ref/r1)"],
    [
      "the key in a fence that holds the other kind of fence",
      "```\n~~~\n\n[sample](./ref/r1)\n```",
    ],
    ["a reference definition", "[old][ref]\n\n[ref]: ./ref/r1"],
    ["a titled link", 'See [the plan](./ref/r1 "why").'],
    ["an address in angle brackets", "See [the plan](<./ref/r1>)."],
    ["the bare address", "See ./ref/r1 for more."],
  ])("does not offer the join with %s", (_, text) => {
    expect(joinable(withLink(text))).toBe(false);
  });

  it("looks only at keys the version links, and whole keys", () => {
    expect(
      joinable(
        content("`[sample](./ref/r10)` and [the plan](./ref/r1).\n", [
          card("r1", "old"),
        ]),
      ),
    ).toBe(false);
    expect(
      joinable(
        content("`[sample](./ref/r10)`\n\nSee [the plan](./ref/r1).", [
          card("r1", "old"),
        ]),
      ),
    ).toBe(true);
  });
});
