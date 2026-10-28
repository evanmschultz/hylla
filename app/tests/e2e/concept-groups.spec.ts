import { readFileSync } from "node:fs";
import path from "node:path";
import { expect, test } from "./protocol-capture";

/**
 * The browser tier's own corpus carries concept groups.
 *
 * WHY THIS SPEC EXISTS: until `--seed-concepts`, no corpus anywhere held a
 * `concept.Concept` node — not the seeded fixture and not the dogfood db — so
 * any concept surface had nothing to be reviewed against. This spec is what a
 * concept view can now be built on top of.
 *
 * WHAT IT GUARDS, exactly: that `playwright.config.ts` still hands the
 * devserver its concept declaration, and that the declared groups survive to
 * the `/graph_view` wire. It does NOT guard rendering — no concept surface
 * exists yet, and Playwright is the wrong instrument for a JSON contract
 * (HYLLA.md §9). The write path itself is guarded in Rust, against the real
 * binary: `crates/hylla-fe-api/tests/devserver_concept_seed.rs`.
 *
 * WHAT THE SEEDED GROUPS DO NOT REPRESENT: a real group is an embeddings
 * prefilter plus an LLM pairwise verdict. These verdicts are declared by hand
 * in `fixtures/e2e-seed-concepts.json`, whose `honesty` field says so. Nothing
 * here evidences extraction quality. The declared summary IS served: mint
 * writes it into the concept node, and `summary` on the wire is read from there
 * (`crates/hylla-search/src/analytics/concept_group.rs`), asserted below
 * against the declaration file itself.
 *
 * NOT A COMMUNITY. A concept group's members may share no edges at all —
 * `stock-shortfall`'s three members call none of one another, which is asserted
 * below. The word community stays reserved for topological detection, which
 * this workspace does not implement.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

const SEED_SCOPE = {
  Artifact: { artifact_id: "hylla-fixture/e2e-seed", branch: "main" },
} as const;

interface ConceptGroupWire {
  concept_id: string;
  slug: string;
  summary: string;
  members: string[];
}

/** The declared summary per slug, read from the file the devserver seeds from. */
function declaredSummaries(): Map<string, string> {
  const declared = JSON.parse(
    readFileSync(
      path.resolve(
        import.meta.dirname,
        "../../../fixtures/e2e-seed-concepts.json",
      ),
      "utf8",
    ),
  ) as { concepts: { name: string; summary: string }[] };
  return new Map(
    declared.concepts.map((c) => [
      c.name.toLowerCase().replace(/\s+/g, "-"),
      c.summary,
    ]),
  );
}

/** The two fields this spec reads off `hylla_fe_api::GraphViewEdge`. */
interface GraphViewWire {
  edges: { from: string; to: string }[];
  concept_groups: ConceptGroupWire[];
}

test.describe("concept groups in the seeded corpus", () => {
  test("the seeded corpus serves the declared concept groups", async ({
    request,
  }, testInfo) => {
    // A JSON contract is viewport-agnostic, so it runs once.
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "wire contract runs once (viewport-agnostic)",
    );

    const res = await request.post(`http://${BACKEND}/graph_view`, {
      data: { scope: SEED_SCOPE, kinds: [], include_concept_groups: true },
    });
    expect(res.ok(), `POST /graph_view → ${res.status()}`).toBe(true);
    const view = (await res.json()) as GraphViewWire;

    const bySlug = new Map(view.concept_groups.map((g) => [g.slug, g]));
    expect(
      [...bySlug.keys()].sort(),
      "fixtures/e2e-seed-concepts.json declares exactly these three",
    ).toEqual([
      "money-in-minor-units",
      "proportional-reduction",
      "stock-shortfall",
    ]);

    // Each group carries the summary its declaration minted, never its slug.
    const declared = declaredSummaries();
    expect([...declared.keys()].sort()).toEqual([...bySlug.keys()].sort());
    for (const [slug, summary] of declared) {
      expect(bySlug.get(slug)?.summary, `${slug}'s summary`).toBe(summary);
    }

    // Membership spans files — the cross-file property a concept group exists for.
    const money = bySlug.get("money-in-minor-units") as ConceptGroupWire;
    const moneyFiles = new Set(
      money.members.map((id) => id.split("/src/")[1]?.split("/")[0]),
    );
    expect(moneyFiles, "members span three files").toEqual(
      new Set(["pricing.rs", "inventory.rs", "report.rs"]),
    );

    // NOT a community: these three share no edge with one another. This is the
    // assertion that would fail if anyone re-derived membership from topology.
    const shortfall = bySlug.get("stock-shortfall") as ConceptGroupWire;
    expect(shortfall.members.length).toBe(3);
    const within = view.edges.filter(
      (e) =>
        shortfall.members.includes(e.from) && shortfall.members.includes(e.to),
    );
    expect(within, "concept-group members need share no edges").toEqual([]);
  });
});
