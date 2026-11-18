// @vitest-environment jsdom

import type { KanbanLink, LinkRequest } from "@/lib/hylla";
import { cleanup, render, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { Content } from "./boardDraftMeta";
import { CardText, LinkOpenerContext } from "./CardText";
import { joinable, joinVersions } from "./joinVersions";

afterEach(cleanup);

const card = (key: string, id: string): LinkRequest => ({
  key,
  target: { kind: "card", id },
});
const content = (text: string, links: LinkRequest[]): Content => ({
  text,
  to: [],
  links,
});

/**
 * What the app's own renderer draws for `drawn`: each Hylla link as its label
 * and the card its key names in the draft's links, in order, and every word
 * on screen. Nothing is opened: the opener does nothing. `count` is how
 * many links the text must draw before it is read.
 */
async function drawn(
  { text, links }: Content,
  count: number,
): Promise<{ links: [label: string, names: string][]; words: string }> {
  const { container, unmount } = render(
    <LinkOpenerContext.Provider value={() => () => {}}>
      <CardText
        text={text}
        shownAs="rendered"
        under={2}
        links={links as KanbanLink[]}
      />
    </LinkOpenerContext.Provider>,
  );
  const anchors = () => [
    ...container.querySelectorAll<HTMLAnchorElement>("a[data-hylla-ref]"),
  ];
  await waitFor(() => expect(anchors()).toHaveLength(count));
  const out = {
    links: anchors().map((a): [string, string] => {
      const key = a.getAttribute("href")?.slice(1);
      const target = links.find((l) => l.key === key)?.target;
      return [
        a.textContent ?? "",
        target?.kind === "card" ? target.id : "none",
      ];
    }),
    words: container.textContent ?? "",
  };
  unmount();
  return out;
}

const BOX = content("The box's [own](./ref/r1) and [ten](./ref/r10).", [
  card("r1", "new"),
  card("r10", "box-ten"),
]);
const BOARD_LINKS = [card("r1", "old"), card("r10", "board-ten")];

/**
 * The join against the app's renderer, where the board and the box use the
 * same keys for different cards. This is about the rename only: joining two
 * texts can change how either reads across the seam, renamed or not.
 */
describe("joinVersions, as the renderer draws it", () => {
  it.each([
    ["a plain link", "See [the plan](./ref/r1).", 1],
    ["a link in a list item", "- See [the plan](./ref/r1)\n- more", 1],
    ["a link in a heading", "# [The plan](./ref/r1)\n\nWords.", 1],
    [
      "two keys, one twice",
      "It's [the plan](./ref/r1), [ten](./ref/r10) and [again](./ref/r1).",
      3,
    ],
    [
      "links in a numbered list and bold",
      "1. **Read** [the plan](./ref/r1)\n2. [Ten](./ref/r10) *here*",
      2,
    ],
  ])("after a clash, %s is drawn with the key of the card it named, and no word changes", async (_, text, count) => {
    const board = content(text, BOARD_LINKS);
    expect(joinable(board)).toBe(true);
    const before = [
      ...(await drawn(board, count)).links,
      ...(await drawn(BOX, 2)).links,
    ];
    const joined = joinVersions(board, BOX);
    expect(joined.text).not.toBe(`${text}\n\n${BOX.text}`);
    const after = await drawn(joined, count + 2);
    expect(after.links).toEqual(before);
    // The same two texts joined with nothing renamed: the words on screen.
    const unrenamed = await drawn(
      { ...joined, text: `${text}\n\n${BOX.text}` },
      count + 2,
    );
    expect(after.words).toBe(unrenamed.words);
  });

  // The control: on a text `joinable` refuses, the same check does catch a
  // rename that changes the person's literal words.
  it("on a refused text, a forced join would change words on screen", async () => {
    const text = "Write `[sample](./ref/r1)` to link [the plan](./ref/r1).";
    const board = content(text, BOARD_LINKS);
    expect(joinable(board)).toBe(false);
    const joined = joinVersions(board, BOX);
    const after = await drawn(joined, 3);
    const unrenamed = await drawn(
      { ...joined, text: `${text}\n\n${BOX.text}` },
      3,
    );
    expect(after.words).not.toBe(unrenamed.words);
  });
});
