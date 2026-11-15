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
 * version in plain prose whose every link is the plain link the box writes.
 * Anything that could make a link's bytes the person's literal words (code,
 * a quote, raw HTML, an escape, math, a title, a definition) takes the offer
 * away, wherever it stands in the text.
 */
describe("joinable", () => {
  const withLink = (text: string) => content(text, [card("r1", "old")]);

  it.each([
    ["no links at all", content("Plain words, `code` and all.")],
    ["a plain link", withLink("See [the plan](./ref/r1).")],
    ["a plain link in a list item", withLink("- See [the plan](./ref/r1)")],
    ["a plain link in a heading", withLink("# [The plan](./ref/r1)")],
    [
      "two plain links on one line",
      withLink("See [the plan](./ref/r1) and [again](./ref/r1)."),
    ],
    [
      "plain links to several keys, over several paragraphs",
      withLink("It's [the plan](./ref/r1).\n\n1. [Other](./ref/r10)\n"),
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
    [
      "the key in code indented after a list marker",
      "-     [sample](./ref/r1)",
    ],
    ["the key in code tabbed after a list marker", "-\t\t[sample](./ref/r1)"],
    ["the key in a code span", "Write `[sample](./ref/r1)` to link."],
    [
      "the key after a backtick in the same paragraph",
      "A ` stray tick, then [the plan](./ref/r1).",
    ],
    [
      "code elsewhere that does not name the key",
      "Run `cargo test`.\n\nSee [the plan](./ref/r1).",
    ],
    [
      "a plain link after a closed fence",
      "```\nlet x = 1;\n```\n\nSee [the plan](./ref/r1).",
    ],
    ["the key in a fence", "```\n[sample](./ref/r1)\n```"],
    ["the key in an indented tilde fence", "  ~~~\n[sample](./ref/r1)\n  ~~~"],
    ["the key in a fence never closed", "~~~\ntext\n\n[sample](./ref/r1)"],
    [
      "the key in a fence that holds the other kind of fence",
      "```\n~~~\n\n[sample](./ref/r1)\n```",
    ],
    [
      "the key after a four-tilde fence that three tildes do not close",
      "~~~~\ncode\n~~~\n[sample](./ref/r1)",
    ],
    ["the key in a fence in a quote", "> ~~~\n> [sample](./ref/r1)\n> ~~~"],
    ["a link in a quote", "> See [the plan](./ref/r1)."],
    ["a link on an indented line", "- item\n  [the plan](./ref/r1)"],
    ["raw HTML", "<pre>\n[sample](./ref/r1)\n</pre>"],
    ["an escaped bracket", "Write \\[sample](./ref/r1) to link."],
    ["math", "$ [sample](./ref/r1) $"],
    ["a reference definition", "[old][ref]\n\n[ref]: ./ref/r1"],
    [
      "a definition in a list item, with a link as its address",
      "- [ref]: [sample](./ref/r1)",
    ],
    ["a titled link", 'See [the plan](./ref/r1 "why").'],
    [
      "the key in another link's title",
      'See [a](https://example.com " [sample](./ref/r1)") too.',
    ],
    ["an address in angle brackets", "See [the plan](<./ref/r1>)."],
    ["the bare address", "See ./ref/r1 for more."],
    ["the link's end with no label before it", "See the plan](./ref/r1)."],
    ["a label that holds brackets", "See [the [old] plan](./ref/r1)."],
    ["a label over two lines", "See [the\nplan](./ref/r1)."],
    [
      "a link written straight after a web address",
      "See www.example.com/[sample](./ref/r1).",
    ],
    [
      "a plain link beside a link of another form",
      "See [the plan](./ref/r1) and [a site](https://example.com).",
    ],
  ])("does not offer the join with %s", (_, text) => {
    expect(joinable(withLink(text))).toBe(false);
  });
});
