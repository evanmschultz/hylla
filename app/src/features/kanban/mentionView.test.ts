import type { LinkRequest } from "@/lib/hylla";
import { describe, expect, it } from "vitest";
import { linkMarkdown } from "./LinkPicker";
import { fromShown, putMention, viewMentions } from "./mentionView";

const card = (key: string): LinkRequest => ({
  key,
  target: { kind: "card", id: `card-${key}` },
});

describe("a picked [[ link in the composer's box (Rule Zero)", () => {
  it("shows as its words; the text keeps its link", () => {
    const text = `See ${linkMarkdown("Plan [v2]", "r1")} now`;
    const view = viewMentions(text, [card("r1")]);
    expect(view.shown).toBe("See Plan [v2] now");
    expect(view.spans).toEqual([
      {
        key: "r1",
        link: true,
        at: 4,
        end: 4 + linkMarkdown("Plan [v2]", "r1").length,
        shownAt: 4,
        shownEnd: 13,
      },
    ]);
  });

  it("is found by its own key only, and a link the item does not hold shows as written", () => {
    const text = "[a](./ref/r12) [b](./ref/r1)";
    expect(viewMentions(text, [card("r1")]).shown).toBe("[a](./ref/r12) b");
    expect(viewMentions(text, []).shown).toBe(text);
  });

  it("turns to plain words once edited inside; an edit beside it keeps the link", () => {
    const text = `See ${linkMarkdown("Target card", "r1")}`;
    const view = viewMentions(text, [card("r1")]);
    expect(fromShown(text, view, "See Targt card")).toBe("See Targt card");
    expect(fromShown(text, view, "So See Target card")).toBe(`So ${text}`);
  });

  it("sits with a mention, each shown as its words", () => {
    const text = `${linkMarkdown("@planner", "p")} see ${linkMarkdown("Target", "r1")}`;
    const view = viewMentions(text, [
      { key: "p", target: { kind: "person", name: "planner" } },
      card("r1"),
    ]);
    expect(view.shown).toBe("@planner see Target");
    expect(view.spans.map((s) => [s.key, s.link])).toEqual([
      ["p", false],
      ["r1", true],
    ]);
    // A pick at the end goes in after both, which keep their links.
    expect(
      putMention(
        text,
        view,
        view.shown.length,
        view.shown.length,
        linkMarkdown("More", "r2"),
        "",
      ),
    ).toBe(`${text}${linkMarkdown("More", "r2")}`);
  });
});
