import { describe, expect, it } from "vitest";
import {
  CODE_ORIGIN_LABEL,
  codeArea,
  codeKind,
  compactBoard,
  compactCode,
} from "./compact";

describe("compactCode", () => {
  const raw = {
    built_at_commit: "abc",
    nodes: [
      {
        id: "f",
        label: "lib.rs",
        file_type: "code",
        source_file: "crates/hylla-x/src/lib.rs",
      },
      {
        id: "g",
        label: "go()",
        file_type: "code",
        source_file: "crates/hylla-x/src/lib.rs",
        _callable: true,
      },
      { id: "u", label: "String", file_type: "code", source_file: "" },
      {
        id: "d",
        label: "A doc",
        file_type: "document",
        source_file: "README.md",
      },
    ],
    links: [
      { source: "f", target: "g", relation: "contains" },
      { source: "g", target: "u", relation: "calls" },
      { source: "g", target: "d", relation: "references" },
      { source: "g", target: "g", relation: "calls" },
    ],
  };

  it("keeps code, and counts every node and line it leaves out with the reason", () => {
    const out = compactCode(raw, "graph.json");
    expect(out.nodes.map((n) => n[0])).toEqual(["f", "g", "u"]);
    expect(out.edges).toEqual([
      [0, 1, 0],
      [1, 2, 1],
    ]);
    expect(out.relations).toEqual(["contains", "calls"]);
    expect(out.left_out).toEqual([
      { reason: "not code (document)", nodes: 1, edges: 0 },
      { reason: "an end is not code", nodes: 0, edges: 1 },
      { reason: "points at itself", nodes: 0, edges: 1 },
    ]);
  });

  it("says the graph is graphify's structure, never summarised", () => {
    const out = compactCode(raw, "graph.json");
    expect(out.origin).toBe("graphify");
    expect(CODE_ORIGIN_LABEL[out.origin]).toBe("graphify structure");
    expect(CODE_ORIGIN_LABEL["hylla-structural"]).toBe("structural only");
  });

  it("refuses a file without nodes and links", () => {
    expect(() => compactCode({}, "x.json")).toThrow(/no nodes\/links/);
  });

  it("names kinds and areas from graphify's own fields", () => {
    expect(codeKind(raw.nodes[0])).toBe("file");
    expect(codeKind(raw.nodes[1])).toBe("function");
    expect(codeKind(raw.nodes[2])).toBe("unresolved");
    const at = { source_file: "crates/a/src/lib.rs" };
    expect(codeKind({ ...at, label: ".new()" })).toBe("function");
    expect(codeKind({ ...at, label: "SettingsError" })).toBe("type");
    expect(codeKind({ ...at, label: "MAX_ROWS" })).toBe("constant");
    expect(codeKind({ ...at, label: "nodes" })).toBe("value");
    expect(codeArea("crates/hylla-x/src/lib.rs")).toBe("hylla-x");
    expect(codeArea("app/src/features/graph/x.ts")).toBe("app/graph");
    expect(codeArea("")).toBe("unresolved");
  });
});

describe("compactBoard", () => {
  it("keeps decisions, turns a shapes line into 'the target relies on the holder', and counts the rest", () => {
    const out = compactBoard(
      {
        nodes: [
          { id: "sec-f", kind: "group", title: "F · The foundation" },
          {
            id: "f1",
            kind: "decision",
            ident: "F1",
            title: "F1 · Links",
            parent: "sec-f",
            needsYou: true,
            answer: [],
            options: [
              {
                label: "a",
                short: "A",
                text: "A.",
                tags: ["Rec"],
                changes: ["f2", "gone"],
              },
            ],
          },
          {
            id: "f2",
            kind: "decision",
            ident: "F2",
            title: "F2 · Address",
            parent: "sec-f",
            answer: ["a"],
            options: [],
          },
        ],
        edges: [
          { from: "f1", to: "f2", kind: "shapes" },
          { from: "sec-f", to: "f1", kind: "shapes" },
          { from: "sec-f", to: "f1", kind: "contains" },
        ],
      },
      "board.json",
    );
    expect(out.nodes.map((n) => n.id)).toEqual(["f1", "f2"]);
    expect(out.edges).toEqual([["f2", "f1"]]);
    expect(out.nodes[0].options[0]).toMatchObject({
      rec: true,
      changes: ["f2"],
    });
    expect(out.nodes[0].needs_you).toBe(true);
    expect(out.nodes[1].answered).toBe(true);
    expect(out.left_out.reduce((a, l) => a + l.edges, 0)).toBe(2);
    expect(out.left_out.reduce((a, l) => a + l.nodes, 0)).toBe(1);
  });
});
