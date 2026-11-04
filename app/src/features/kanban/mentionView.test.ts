import type { LinkRequest } from "@/lib/hylla";
import { describe, expect, it } from "vitest";
import { linkMarkdown } from "./LinkPicker";
import {
  fromShown,
  putMention,
  relinkRestored,
  viewMentions,
} from "./mentionView";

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

describe("an Undo or Redo that writes a pick's name back", () => {
  const planner = (key: string): LinkRequest => ({
    key,
    target: { kind: "person", name: "planner" },
  });

  it("links the name it wrote back, where it wrote it", () => {
    // The step put back the "e" an edit had taken out of the name.
    expect(
      relinkRestored(
        "Ask @planner now",
        [planner("r1")],
        "Ask @plannr now",
        "Ask @planner now",
      ),
    ).toEqual({
      text: `Ask ${linkMarkdown("@planner", "r1")} now`,
      names: ["planner"],
    });
  });

  it("links a name a step took a typed letter out of", () => {
    // Nothing is written, only taken: the run is empty, inside the name.
    expect(
      relinkRestored(
        "@planner ok",
        [planner("r1")],
        "@planXner ok",
        "@planner ok",
      ).names,
    ).toEqual(["planner"]);
  });

  it("leaves the same name the step did not reach as typed text", () => {
    const text = "@planner and @plannr";
    expect(
      relinkRestored(
        text,
        [planner("r1")],
        "@planner and @plannr x",
        "@planner and @plannr",
      ),
    ).toEqual({ text, names: [] });
  });

  it("leaves a link the text still holds, and a name already shown as one", () => {
    const text = `${linkMarkdown("@planner", "r1")} ok`;
    expect(
      relinkRestored(
        text,
        [planner("r1"), planner("r2")],
        "@plannr ok",
        "@planner ok",
      ),
    ).toEqual({ text, names: [] });
  });

  it("links a whole name the step wrote back", () => {
    expect(
      relinkRestored(
        "Ask @planner now",
        [planner("r1")],
        "Ask  now",
        "Ask @planner now",
      ).names,
    ).toEqual(["planner"]);
  });

  it("leaves a name the step wrote only beside, before it or after it", () => {
    for (const [was, next] of [
      ["@planner ok", "hi @planner ok"],
      ["@planner", "@planner ok"],
    ]) {
      expect(relinkRestored(next, [planner("r1")], was, next)).toEqual({
        text: next,
        names: [],
      });
    }
  });

  it("links a name beside another mention, touching it or not", () => {
    const lead: LinkRequest = {
      key: "r2",
      target: { kind: "person", name: "lead" },
    };
    const shown = linkMarkdown("@lead", "r2");
    for (const [text, was, next, want] of [
      [
        `${shown} @planner`,
        "@lead @plannr",
        "@lead @planner",
        `${shown} ${linkMarkdown("@planner", "r1")}`,
      ],
      [
        `${shown}@planner`,
        "@lead@plannr",
        "@lead@planner",
        `${shown}${linkMarkdown("@planner", "r1")}`,
      ],
      [
        `@planner${shown}`,
        "@plannr@lead",
        "@planner@lead",
        `${linkMarkdown("@planner", "r1")}${shown}`,
      ],
    ]) {
      expect(relinkRestored(text, [planner("r1"), lead], was, next)).toEqual({
        text: want,
        names: ["planner"],
      });
    }
  });

  it("links nothing again for a link the text still holds, though its name is typed elsewhere too", () => {
    const text = `${linkMarkdown("@planner", "r1")} and @planner`;
    expect(
      relinkRestored(
        text,
        [planner("r1")],
        "@planner and @plannr",
        "@planner and @planner",
      ),
    ).toEqual({ text, names: [] });
  });

  it("links a name again when the step puts back an @ typed just before it", () => {
    // Taking out an "@" typed before a mention reads as taking the
    // mention's own "@" (`fromShown`), so it ends the mention; putting it
    // back brings the mention back.
    const linked = `@${linkMarkdown("@planner", "r1")}`;
    expect(
      fromShown(linked, viewMentions(linked, [planner("r1")]), "@planner"),
    ).toBe("@planner");
    expect(
      relinkRestored("@@planner", [planner("r1")], "@planner", "@@planner"),
    ).toEqual({
      text: `@${linkMarkdown("@planner", "r1")}`,
      names: ["planner"],
    });
  });

  it("answers a step that changed nothing with the text as it is", () => {
    expect(
      relinkRestored("@planner", [planner("r1")], "@planner", "@planner"),
    ).toEqual({ text: "@planner", names: [] });
  });

  it("leaves a typed name as typed text when the step only takes a letter typed against its edge", () => {
    // A letter typed against a name's edge never ends its mention
    // (`fromShown`), so taking one back there brings no pick back.
    for (const [was, next] of [
      ["@plannerx ok", "@planner ok"],
      ["x@planner ok", "@planner ok"],
    ]) {
      expect(relinkRestored(next, [planner("r1")], was, next)).toEqual({
        text: next,
        names: [],
      });
    }
  });
});
