import { test, type APIRequestContext } from "@playwright/test";

/**
 * Guard for specs that deep-link a corpus scope the harness does not create.
 *
 * `playwright.config.ts` runs the devserver `--seed-fixture` with no `--db`, so
 * the harness corpus is in-memory and holds one small artifact. A spec pinned to
 * the dogfood `hylla@main` corpus has nothing to assert against there, and the FE
 * correctly fail-louds on the unknown scope. Skipping with the missing scope
 * NAMED is what keeps that honest: an unexplained red reads as a product defect,
 * and a silent skip reads as a pass (HYLLA.md §3).
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";

interface ArtifactSummaryWire {
  artifact: { artifact_id: string; branch: string };
}

/** `artifact_id@branch` keys the live devserver currently serves. */
async function liveScopeKeys(request: APIRequestContext): Promise<string[]> {
  const res = await request.get(`http://${BACKEND}/artifacts`);
  if (!res.ok()) {
    throw new Error(
      `GET http://${BACKEND}/artifacts → ${res.status()}. The corpus-scope guard ` +
        "cannot distinguish an unprovisioned corpus from a dead backend, so it " +
        "refuses to convert this into a skip.",
    );
  }
  const artifacts = (await res.json()) as ArtifactSummaryWire[];
  return artifacts.map((a) => `${a.artifact.artifact_id}@${a.artifact.branch}`);
}

/**
 * Skips the running test when `artifactId@branch` is absent from the live
 * corpus, naming the wanted scope, what is actually served, and how to provision.
 * An unreachable or erroring backend THROWS instead — that is a real failure and
 * must never be laundered into a skip.
 */
export async function skipUnlessScopePresent(
  request: APIRequestContext,
  artifactId: string,
  branch: string,
  provisionHint: string,
): Promise<void> {
  const keys = await liveScopeKeys(request);
  const wanted = `${artifactId}@${branch}`;
  test.skip(
    !keys.includes(wanted),
    `corpus scope "${wanted}" is absent from the live corpus at ${BACKEND} ` +
      `(served: ${keys.join(", ") || "none"}). ${provisionHint}`,
  );
}

/** The dogfood measurement scope FE2 search and FE3b scale both assert against. */
export const DOGFOOD_SCOPE = { artifact_id: "hylla", branch: "main" } as const;

/**
 * [`skipUnlessScopePresent`] for [`DOGFOOD_SCOPE`]. The hint points at the ruled
 * fixture rather than any corpus named `hylla@main`: these specs assert exact
 * pinned counts, so an inferred corpus would fail loud on the numbers instead of
 * reporting the real gap (HYLLA.md §3, G12).
 */
export async function skipUnlessDogfoodCorpus(
  request: APIRequestContext,
): Promise<void> {
  await skipUnlessScopePresent(
    request,
    DOGFOOD_SCOPE.artifact_id,
    DOGFOOD_SCOPE.branch,
    "The harness seeds crates/hylla-model/src only (--seed-fixture, no --db). " +
      "Run the devserver with --db pointed at the DL-104 fixture named in " +
      "docs/fixtures/FE3B_E4C0_FIXTURE.json and HYLLA_E2E_REUSE_SERVER=1, then " +
      "re-run: see app/tests/e2e/README.md.",
  );
}
