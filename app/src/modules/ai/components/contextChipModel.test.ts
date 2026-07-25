import { describe, expect, it } from "vitest";
import { stripUserContextBlocks } from "./contextChipModel";

describe("stripUserContextBlocks", () => {
  it("gives duplicate context markers stable unique semantic keys", () => {
    const text = [
      '<file name="same.ts">first</file>',
      '<selection source="editor">one\ntwo</selection>',
      '<file name="same.ts">second\nthird</file>',
      '<snippet name="same">alpha</snippet>',
      '<snippet name="same">beta</snippet>',
    ].join("\n");

    const first = stripUserContextBlocks(text);
    const rerender = stripUserContextBlocks(text);

    expect(first).toEqual(rerender);
    expect(first.text).toBe("");
    expect(first.chips).toEqual([
      {
        key: JSON.stringify(["selection", "editor", 0]),
        kind: "selection",
        source: "editor",
        lines: 2,
      },
      {
        key: JSON.stringify(["file", "same.ts", 0]),
        kind: "file",
        name: "same.ts",
        lines: 1,
      },
      {
        key: JSON.stringify(["file", "same.ts", 1]),
        kind: "file",
        name: "same.ts",
        lines: 2,
      },
      {
        key: JSON.stringify(["snippet", "same", 0]),
        kind: "snippet",
        name: "same",
      },
      {
        key: JSON.stringify(["snippet", "same", 1]),
        kind: "snippet",
        name: "same",
      },
    ]);
    expect(new Set(first.chips.map((chip) => chip.key)).size).toBe(5);
  });

  it("keeps a chip key stable when an unrelated preceding body changes", () => {
    const targetKey = (precedingBody: string) => {
      const result = stripUserContextBlocks(
        `<file name="before.ts">${precedingBody}</file>\n<file name="target.ts">target</file>`,
      );
      return result.chips.find(
        (chip) => chip.kind === "file" && chip.name === "target.ts",
      )?.key;
    };

    expect(targetKey("short")).toBe(targetKey("much\nlonger\nreplacement"));
    expect(targetKey("short")).toBe(JSON.stringify(["file", "target.ts", 0]));
  });

  it("preserves legacy sequential parsing for nested markers", () => {
    const result = stripUserContextBlocks(
      [
        '<file name="outer.ts">before',
        '<selection source="editor">selected',
        "lines</selection>",
        "after</file>",
      ].join("\n"),
    );

    expect(result.text).toBe("");
    expect(result.chips).toEqual([
      {
        key: JSON.stringify(["selection", "editor", 0]),
        kind: "selection",
        source: "editor",
        lines: 2,
      },
      {
        key: JSON.stringify(["file", "outer.ts", 0]),
        kind: "file",
        name: "outer.ts",
        lines: 3,
      },
    ]);
  });
});
