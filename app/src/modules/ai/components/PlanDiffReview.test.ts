import { describe, expect, it } from "vitest";

import { diffPreviewLines } from "./PlanDiffReview";

describe("diffPreviewLines", () => {
  it("gives duplicate lines deterministic, occurrence-aware keys", () => {
    const lines = diffPreviewLines(
      "duplicate\nduplicate\nkept",
      "kept\nadded\nadded",
    );

    expect(lines).toEqual([
      {
        kind: "del",
        text: "duplicate",
        key: '["del","duplicate",1]',
      },
      {
        kind: "del",
        text: "duplicate",
        key: '["del","duplicate",2]',
      },
      {
        kind: "add",
        text: "added",
        key: '["add","added",1]',
      },
      {
        kind: "add",
        text: "added",
        key: '["add","added",2]',
      },
    ]);
  });

  it("escapes line text so delimiter-like content cannot collide", () => {
    const lines = diffPreviewLines('x","1]\nx","1]\nkept', "kept");

    expect(lines.map((line) => JSON.parse(line.key))).toEqual([
      ["del", 'x","1]', 1],
      ["del", 'x","1]', 2],
    ]);
    expect(new Set(lines.map((line) => line.key)).size).toBe(lines.length);
  });
});
