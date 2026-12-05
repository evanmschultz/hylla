import { describe, expect, it } from "vitest";
import {
  DOGFOOD_PROVISION_HINT,
  GRAPH_SCALE_FIXTURE_CARD,
  missingDatabaseSkipReason,
} from "./e2e/retired-fixture";

describe("the retired graph-scale fixture", () => {
  it("names its card in the corpus hint and no longer sends the reader to the deleted db", () => {
    expect(GRAPH_SCALE_FIXTURE_CARD).toBe(
      "graph-scale-test-without-fe3b-db-2026-11-08",
    );
    expect(DOGFOOD_PROVISION_HINT).toContain(GRAPH_SCALE_FIXTURE_CARD);
    expect(DOGFOOD_PROVISION_HINT).toContain("deleted");
    for (const gone of ["DL-", "--db pointed at", "HYLLA_E2E_REUSE_SERVER"]) {
      expect(DOGFOOD_PROVISION_HINT, gone).not.toContain(gone);
    }
  });

  it("skips only when the database file is absent, naming the path and the card", () => {
    const path = "/lane/.hylla/dogfood-fe3b-e4c0.db";
    const cases: { name: string; exists: boolean; skips: boolean }[] = [
      { name: "file present", exists: true, skips: false },
      { name: "file absent", exists: false, skips: true },
    ];
    for (const c of cases) {
      const reason = missingDatabaseSkipReason(path, c.exists);
      if (!c.skips) {
        expect(reason, c.name).toBeNull();
        continue;
      }
      expect(reason, c.name).toContain(path);
      expect(reason, c.name).toContain(GRAPH_SCALE_FIXTURE_CARD);
    }
  });
});
