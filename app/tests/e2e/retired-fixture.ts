/**
 * The `hylla@main` database that `search.spec.ts` and `graph-scale.spec.ts`
 * were pinned to is deleted, by the developer's ruling. Until a graph-scale
 * fixture on the current schema exists, both specs report a declared skip that
 * names the card holding that work, never a pass.
 */

export const GRAPH_SCALE_FIXTURE_CARD =
  "graph-scale-test-without-fe3b-db-2026-11-08";

/** The provision hint the dogfood corpus guard gives when `hylla@main` is absent. */
export const DOGFOOD_PROVISION_HINT =
  "The harness seeds fixtures/e2e-seed only (--seed-fixture, no --db). " +
  "The hylla@main fixture database these specs were pinned to is deleted; " +
  "a graph-scale fixture on the current schema is later work on card " +
  `${GRAPH_SCALE_FIXTURE_CARD}. See app/tests/e2e/README.md.`;

/**
 * The skip reason when the database the scale evidence hashes is absent, or
 * null when it is there. Without the file the identity evidence has nothing to
 * read, so the run is a declared skip rather than a harness error.
 */
export function missingDatabaseSkipReason(
  databasePath: string,
  exists: boolean,
): string | null {
  if (exists) return null;
  return (
    `the fixture database ${databasePath} is absent: the hylla@main fixture ` +
    "db is deleted, and a graph-scale fixture on the current schema is later " +
    `work on card ${GRAPH_SCALE_FIXTURE_CARD}.`
  );
}
