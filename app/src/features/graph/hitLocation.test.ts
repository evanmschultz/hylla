import { describe, expect, it } from "vitest";
import {
  decodeIdSegment,
  hitLocation,
  hitWhere,
  idSegments,
  markRuns,
  sharedArtifact,
  splitHitId,
} from "./hitLocation";

/**
 * Ids here are verbatim from a live `POST /search` against the dogfood
 * `hylla@main` corpus. The three `expected_snapshot` rows share a name, a kind
 * AND a file, so only a segment below the file can tell them apart — a
 * synthesised id would not have that property and would prove nothing.
 */

describe("splitHitId", () => {
  it("cuts at the first slash after the artifact's @branch", () => {
    expect(
      splitHitId(
        "hylla@main/./crates/hylla-mcp/src/authority.rs/VersionPin/Snapshot",
      ),
    ).toEqual({
      artifact: "hylla@main",
      path: "crates/hylla-mcp/src/authority.rs/VersionPin/Snapshot",
    });
  });

  it("keeps slashes that belong to the artifact id itself", () => {
    expect(splitHitId("github.com/me/foo@main/README.md/install")).toEqual({
      artifact: "github.com/me/foo@main",
      path: "README.md/install",
    });
  });

  it("splits where the stored-id parser splits, an @ in the artifact or below it", () => {
    // (name, id, artifact, path)
    const cases: ReadonlyArray<[string, string, string, string]> = [
      [
        "a remote id",
        "github.com/owner/repo@main/src/f.rs",
        "github.com/owner/repo@main",
        "src/f.rs",
      ],
      [
        "a path under home",
        "~/work/repo@main/src/f.rs",
        "~/work/repo@main",
        "src/f.rs",
      ],
      // The text alone does not say which @ ends the artifact: the first
      // that leaves a valid artifact and branch is taken, as in Rust.
      [
        "a path under home with an @",
        "~/a@b/repo@main/src/f.rs",
        "~/a@b",
        "repo@main/src/f.rs",
      ],
      [
        "an @ ending a folder name",
        "/Users/me/old@/repo@main/src/f.rs",
        "/Users/me/old@/repo@main",
        "src/f.rs",
      ],
      [
        "a scoped segment after the branch",
        "github.com/owner/repo@main/node_modules/@types/x.d.ts",
        "github.com/owner/repo@main",
        "node_modules/@types/x.d.ts",
      ],
      ["no @", "no-at/x", "", ""],
      ["no artifact before the @", "@main/x", "", ""],
      ["no branch after the @", "x@/y", "", ""],
    ];
    for (const [name, id, artifact, path] of cases) {
      expect(splitHitId(id), name).toEqual({ artifact, path });
    }
  });

  it("reports an artifact-root id as having no path", () => {
    expect(splitHitId("hylla@main")).toEqual({
      artifact: "hylla@main",
      path: "",
    });
  });
});

describe("sharedArtifact", () => {
  it("names the artifact when every hit carries it", () => {
    expect(
      sharedArtifact([
        "hylla@main/./crates/a.rs/X",
        "hylla@main/./crates/b.rs/Y",
      ]),
    ).toBe("hylla@main");
  });

  it("is null when the hits span artifacts, so the key still distinguishes", () => {
    expect(
      sharedArtifact(["hylla@main/./a.rs/X", "other@main/./a.rs/X"]),
    ).toBeNull();
  });

  it("is null for no hits", () => {
    expect(sharedArtifact([])).toBeNull();
  });
});

describe("hitLocation", () => {
  it("surfaces the segment that differs when name, kind and file all repeat", () => {
    const rows = [
      "hylla@main/./crates/hylla-storage/src/traits.rs/WorkingAdvance/expected_snapshot",
      "hylla@main/./crates/hylla-storage/src/traits.rs/WorkingClose/expected_snapshot",
      "hylla@main/./crates/hylla-storage/src/traits.rs/WorkingEdgeClose/expected_snapshot",
    ].map((id) => hitLocation(id, "expected_snapshot", true));
    expect(rows).toEqual([
      "crates/hylla-storage/src/traits.rs/WorkingAdvance",
      "crates/hylla-storage/src/traits.rs/WorkingClose",
      "crates/hylla-storage/src/traits.rs/WorkingEdgeClose",
    ]);
    expect(new Set(rows).size).toBe(3);
  });

  it("keeps the artifact key when the hits span artifacts", () => {
    expect(hitLocation("other@main/./src/lib.rs/parse", "parse", false)).toBe(
      "other@main/src/lib.rs",
    );
  });

  it("keeps a trailing segment that does not merely repeat the name", () => {
    expect(
      hitLocation(
        "hylla@main/./crates/hylla-model/src/lib.rs/snapshot-2",
        "snapshot",
        true,
      ),
    ).toBe("crates/hylla-model/src/lib.rs/snapshot-2");
  });

  it("never empties a single-segment path down to nothing", () => {
    expect(hitLocation("hylla@main/./README.md", "README.md", true)).toBe(
      "README.md",
    );
  });
});

/**
 * Names holding `/` or `%`. Ingest escapes `/` as `%2F` and `%` as `%25`
 * inside a name segment, so each id below is the one ingest would mint for its
 * name. bage gives such names for a TypeScript key it keeps as written
 * (`['a/b']`) and an ambient module (`"pkg/sub"`); the bare forms check that
 * the split never depends on brackets or quotes around the `/`.
 */
const A = "local/bbv-mix@main/";
const SLASH_NAMES: ReadonlyArray<{ id: string; name: string; where: string }> =
  [
    {
      id: `${A}src/frac.ts/num/Frac/a%2Fb`,
      name: "a/b",
      where: "src/frac.ts/num/Frac",
    },
    {
      id: `${A}src/frac.ts/num/Frac/a%2Fb=`,
      name: "a/b=",
      where: "src/frac.ts/num/Frac",
    },
    {
      id: `${A}src/frac.ts/num/Box<4 %2F 2>`,
      name: "Box<4 / 2>",
      where: "src/frac.ts/num",
    },
    {
      id: `${A}shapes.ts/Box/anonymous/['a%2Fb']`,
      name: "['a/b']",
      where: "shapes.ts/Box/anonymous",
    },
    {
      id: `${A}ambient.d.ts/anonymous/"pkg%2Fsub"`,
      name: '"pkg/sub"',
      where: "ambient.d.ts/anonymous",
    },
    {
      id: `${A}src/frac.ts/Frac/a%25b`,
      name: "a%b",
      where: "src/frac.ts/Frac",
    },
  ];

describe("a name holding '/'", () => {
  it("decodes each segment back to the name it was written from", () => {
    expect(decodeIdSegment("a%2Fb")).toBe("a/b");
    expect(decodeIdSegment("a%252Fb")).toBe("a%2Fb");
    expect(decodeIdSegment("100%-done.md")).toBe("100%-done.md");
    expect(idSegments(`${A}ambient.d.ts/anonymous/"pkg%2Fsub"/helper`)).toEqual(
      ["ambient.d.ts", "anonymous", '"pkg/sub"', "helper"],
    );
  });

  it("locates the hit at its parent, never inside its own name", () => {
    for (const { id, name, where } of SLASH_NAMES) {
      expect(hitLocation(id, name, true)).toBe(where);
    }
  });

  it("keeps a parent whose name holds '/' as one tail segment", () => {
    const parts = hitWhere(
      `${A}ambient.d.ts/anonymous/"pkg%2Fsub"/helper`,
      "helper",
      true,
    );
    expect(parts).toEqual({
      head: "ambient.d.ts/anonymous/",
      tail: '"pkg/sub"',
    });
  });

  it("puts the artifact in the head when it is shown", () => {
    expect(hitWhere(`${A}src/frac.ts/num/Frac/a%2Fb`, "a/b", false)).toEqual({
      head: "local/bbv-mix@main/src/frac.ts/num/",
      tail: "Frac",
    });
    expect(hitWhere("hylla@main", "hylla", false)).toEqual({
      head: "",
      tail: "hylla@main",
    });
  });
});

describe("markRuns", () => {
  it("marks every occurrence, case-insensitively", () => {
    expect(markRuns("crate::snapshot::Snapshot", "snapshot")).toEqual([
      { text: "crate::", matched: false },
      { text: "snapshot", matched: true },
      { text: "::", matched: false },
      { text: "Snapshot", matched: true },
    ]);
  });

  it("treats the query as literal text, never a pattern", () => {
    // A regex `.` would mark every character and claim a match nobody made.
    expect(markRuns("abc", ".")).toEqual([{ text: "abc", matched: false }]);
    expect(markRuns("a.c", ".")).toEqual([
      { text: "a", matched: false },
      { text: ".", matched: true },
      { text: "c", matched: false },
    ]);
  });

  it("marks nothing when the name did not carry the query", () => {
    expect(markRuns("copy_snapshot", "veracity")).toEqual([
      { text: "copy_snapshot", matched: false },
    ]);
  });

  it("marks nothing for a blank query", () => {
    expect(markRuns("copy_snapshot", "   ")).toEqual([
      { text: "copy_snapshot", matched: false },
    ]);
  });

  it("marks nothing when the query covers the whole name, separating nothing", () => {
    expect(markRuns("Snapshot", "snapshot")).toEqual([
      { text: "Snapshot", matched: false },
    ]);
  });

  it("still marks a whole-word match that is only PART of the name", () => {
    expect(markRuns("copy_snapshot", "snapshot")).toEqual([
      { text: "copy_", matched: false },
      { text: "snapshot", matched: true },
    ]);
  });
});
