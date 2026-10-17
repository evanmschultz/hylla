import { describe, expect, it } from "vitest";
import { detailRows, detailsWhat, exactTime } from "./itemDetails";

const AT = "2026-10-11T17:20:01Z";

// Item 4 of card 2b257405: every entry's details, as plain rows a person can
// read and copy: who, exactly when, its id, whom it went to, how far it got.
describe("an entry's details", () => {
  it("say who wrote it, exactly when, its id, whom it went to and how far it got", () => {
    const rows = detailRows({
      id: "hylla.work@main/comment/0192",
      author: "planner",
      sent_at: AT,
      to: ["orch", "valv"],
      receipts: [
        { to: "orch", stage: "delivered", at: "2026-10-11T17:20:02Z" },
        { to: "orch", stage: "received", at: "2026-10-11T17:20:05Z" },
      ],
    });
    expect(rows.map((r) => r.label)).toEqual([
      "Written by",
      "Written at",
      "Exact time (UTC)",
      "ID",
      "Sent to",
      "Delivery to orch",
      "Delivery to valv",
    ]);
    const by = Object.fromEntries(rows.map((r) => [r.label, r.value]));
    expect(by["Written by"]).toBe("planner");
    expect(by["Exact time (UTC)"]).toBe(AT);
    expect(by.ID).toBe("hylla.work@main/comment/0192");
    expect(by["Sent to"]).toBe("orch, valv");
    expect(by["Delivery to orch"]).toBe(
      `Received · delivered ${exactTime("2026-10-11T17:20:02Z")} · received ${exactTime("2026-10-11T17:20:05Z")}`,
    );
    expect(by["Delivery to valv"]).toBe("Not delivered yet");
    // The values pasted elsewhere get a Copy button; the rest select as text.
    expect(rows.filter((r) => r.copy).map((r) => r.label)).toEqual([
      "Written by",
      "Exact time (UTC)",
      "ID",
      "Sent to",
    ]);
  });

  it("say plainly when the time was not kept", () => {
    const rows = detailRows({ id: "n1", author: "runtime" });
    const by = Object.fromEntries(rows.map((r) => [r.label, r.value]));
    expect(by["Written at"]).toBe("Time not kept");
    expect(by["Exact time (UTC)"]).toBeUndefined();
  });

  // A write through the board tool names no recipient, yet the tool may still
  // notify someone. The front end cannot know whom, so it claims nothing —
  // as the delivery line under the entry says nothing.
  it.each([
    ["names no recipient", { id: "n1", author: "planner" }],
    ["names an empty recipient list", { id: "n1", author: "planner", to: [] }],
  ])("make no claim about whom it reached when it %s", (_, item) => {
    const rows = detailRows(item);
    expect(rows.map((r) => r.label)).toEqual([
      "Written by",
      "Written at",
      "ID",
    ]);
    expect(rows.some((r) => r.value === "No one")).toBe(false);
    expect(rows.some((r) => r.label.startsWith("Delivery to"))).toBe(false);
  });

  it("show a time that does not parse as it was recorded, never a guess", () => {
    expect(exactTime("yesterday-ish")).toBe("yesterday-ish");
    // A real time is said with its seconds and the reader's own zone.
    expect(exactTime(AT)).toMatch(/2026/);
    expect(exactTime(AT)).toMatch(/\d{1,2}:\d{2}:\d{2}/);
  });

  it("name what the entry is in plain words", () => {
    expect(detailsWhat({ kind: "comment", author: "a" })).toBe("comment by a");
    expect(detailsWhat({ kind: "answer", author: "a" })).toBe("reply by a");
    expect(detailsWhat({ kind: "question", author: "a" })).toBe(
      "question by a",
    );
    expect(
      detailsWhat({
        kind: "board_change",
        change: { action: "moved" },
        author: "a",
      }),
    ).toBe("move by a");
    expect(
      detailsWhat({
        kind: "board_change",
        change: { action: "pinned" },
        author: "a",
      }),
    ).toBe("board change by a");
    expect(detailsWhat({ kind: "card", author: "a" })).toBe("card by a");
    // A desktop that sends no kind: the caller's own word.
    expect(detailsWhat({ author: "a" }, "outcome")).toBe("outcome by a");
  });

  it("tell two entries by one writer apart by their opening words, even sent in one second", () => {
    const at = "2026-10-11T17:20:01Z";
    const first = detailsWhat({
      kind: "comment",
      author: "a",
      sent_at: at,
      body: "First comment.",
    });
    const second = detailsWhat({
      kind: "comment",
      author: "a",
      sent_at: at,
      body: "Second comment.",
    });
    expect(first).toBe("comment by a: First comment.");
    expect(second).toBe("comment by a: Second comment.");
  });

  it("say only the first words of long text, on one line", () => {
    expect(
      detailsWhat({
        kind: "comment",
        author: "a",
        body: "**One** two three four five six seven eight\nnine",
      }),
    ).toBe("comment by a: One two three four five six…");
    // A card or question is known by its title.
    expect(detailsWhat({ kind: "card", author: "a", title: "Ship it" })).toBe(
      "card by a: Ship it",
    );
  });

  it("say a link by its label, never its address", () => {
    const named = detailsWhat({
      kind: "question",
      author: "X",
      title: "Same rule as [the other card](./ref/c1)?",
    });
    expect(named).toBe("question by X: Same rule as the other card?");
  });

  it("fall back to the time when there are no words, to the second", () => {
    const named = detailsWhat({
      kind: "board_change",
      author: "a",
      body: "",
      sent_at: "2026-10-11T17:20:01Z",
    });
    expect(named.startsWith("board change by a, ")).toBe(true);
    expect(named).toMatch(/\d{1,2}:\d{2}:01/);
    // A time that does not parse is said as recorded, never dropped.
    expect(detailsWhat({ kind: "comment", author: "a", sent_at: "soon" })).toBe(
      "comment by a, soon",
    );
  });
});
