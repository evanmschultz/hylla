import type { LinkRequest } from "@/lib/hylla";
import { describe, expect, it } from "vitest";
import type { Content } from "./boardDraftMeta";
import { joinVersions } from "./joinVersions";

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

  it("renames a clashing link in every form Markdown reads, and leaves code as typed", () => {
    const board = [
      'A [real](./ref/r1) link, one [titled](./ref/r1 "why"), one [angled](<./ref/r1>).',
      "In a span: `[sample](./ref/r1)`.",
      "```",
      "[fenced](./ref/r1)",
      "```",
      "And [another](./ref/r10) key that only starts the same.",
    ].join("\n");
    const joined = joinVersions(
      content(board, [card("r1", "old"), card("r10", "ten")]),
      content("The box's [own](./ref/r1).", [card("r1", "new")]),
    );
    expect(joined.text).toBe(
      [
        'A [real](./ref/r2) link, one [titled](./ref/r2 "why"), one [angled](<./ref/r2>).',
        "In a span: `[sample](./ref/r1)`.",
        "```",
        "[fenced](./ref/r1)",
        "```",
        "And [another](./ref/r10) key that only starts the same.",
        "",
        "The box's [own](./ref/r1).",
      ].join("\n"),
    );
    expect(joined.links).toEqual([
      card("r2", "old"),
      card("r10", "ten"),
      card("r1", "new"),
    ]);
  });

  it("keeps the links of a side with no text", () => {
    expect(
      joinVersions(content("", [card("a", "card-a")]), content("Words")),
    ).toEqual(content("Words", [card("a", "card-a")]));
  });
});
