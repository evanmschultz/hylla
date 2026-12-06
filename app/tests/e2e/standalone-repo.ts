import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { loadavg, tmpdir } from "node:os";
import { basename, join } from "node:path";
import { type APIRequestContext, expect, test } from "@playwright/test";
import { BACKEND_URL } from "./backend";

/**
 * A disposable Rust tree a spec can ingest.
 *
 * Every spec that provisions its own artifact needs one, and none of them may
 * point at a crate in this repository. Ingest is language-server-first and the
 * server reads a COPY of the ingest root alone, so a workspace member seeds a
 * copy whose manifest inherits keys no workspace supplies and names
 * dependencies no network can fetch: the server never loads a project, and the
 * ingest either refuses by layout or runs out its deadline. Both have taken the
 * tier down.
 *
 * So the manifest written here declares its own `[workspace]` and no
 * dependency, and the tree lives outside the repository entirely — which also
 * keeps a spec from ever mutating a real checkout.
 *
 * DELIBERATELY TINY. `useGraphData` picks the largest artifact by `node_count`
 * when a page passes no scope, so a provisioned tree bigger than the seeded
 * `fixtures/e2e-seed` crate would capture that default and move the starting
 * scope of every unpinned spec. Two functions in one file cannot.
 */
/**
 * The type and prompt set every ingest of a standalone tree declares: a Rust
 * crate under the shipped prompt set. Both are required on every call.
 */
export const CODE_DECLARATION = {
  artifact_type: "code",
  prompt_profile: "default",
} as const;

export interface StandaloneRepo {
  /** Absolute path to pass as an ingest `repo`. */
  readonly path: string;
  /**
   * A name no other tree has, to give the ingest: the tree is no git
   * repository, so the core refuses it without one.
   */
  readonly name: string;
  /**
   * Rewrites `twice`'s body with a value no earlier call wrote. An ingest of
   * an unchanged tree keeps every row and writes none, so a spec that must see
   * an ingest write calls this first.
   */
  change(): void;
  /** Unlinks the tree. Safe to call twice. */
  remove(): void;
}

function libSource(factor: number): string {
  return (
    "//! A disposable tree for one e2e spec. Two functions, one calling the\n" +
    "//! other, so the ingest produces an edge as well as nodes.\n" +
    "\n" +
    "/// Scales `n`.\n" +
    `pub fn twice(n: i64) -> i64 {\n    n * ${factor}\n}\n` +
    "\n" +
    "/// Scales `n` twice, through [`twice`].\n" +
    "pub fn four_times(n: i64) -> i64 {\n    twice(twice(n))\n}\n"
  );
}

/**
 * Ingest owns a separate bound because a fresh fixture can need a cold
 * language-server session. Setup latency must not spend the page's observation
 * budget, including when no matching warm session exists.
 */
export const INGEST_BUDGET_MS = 120_000;

/**
 * What one `POST /ingest` of a standalone tree declares. The tree is no git
 * checkout, so it is stored under `main`; no field names the branch.
 */
export interface StandaloneIngest {
  readonly repo: string;
  readonly artifact: { readonly artifact_id: string };
  readonly version: string;
}

/**
 * Ingests a standalone tree through the live devserver and returns the
 * report, failing loud on a refusal.
 *
 * The ingest is the setup, not what the test watches, so it runs under its
 * own bound and the time it took is added to the test's: a slow machine
 * moves when the setup finishes, never how long the page has to show what
 * the test asks of it. Counted in the test's own budget, two ingests under
 * load take most of a 30 s test, and the poll after them times out on a page
 * that is right.
 */
export async function ingestStandalone(
  request: APIRequestContext,
  declared: StandaloneIngest,
): Promise<{ nodes_written: number }> {
  const info = test.info();
  const bounded = info.timeout !== 0;
  const timeoutBefore = info.timeout;
  const loadBefore = loadavg().slice(0, 2);
  if (bounded) info.setTimeout(info.timeout + INGEST_BUDGET_MS);
  const started = Date.now();
  const monotonicStart = performance.now();
  let phase = "post";
  let status: number | undefined;
  let postMs: number | undefined;
  let outcome = "error";
  console.info(
    "[standalone-ingest-start]",
    JSON.stringify({
      project: info.project.name,
      title: info.title,
      artifact: declared.artifact,
      version: declared.version,
      loadBefore,
      timeoutBefore,
      timeoutDuring: info.timeout,
    }),
  );
  try {
    const res = await request.post(`${BACKEND_URL}/ingest`, {
      data: {
        ...CODE_DECLARATION,
        repo: declared.repo,
        artifact: { artifact_id: declared.artifact.artifact_id },
        version: declared.version,
      },
      timeout: INGEST_BUDGET_MS,
    });
    postMs = performance.now() - monotonicStart;
    status = res.status();
    phase = "status and body";
    expect(
      res.ok(),
      `ingest of ${declared.artifact.artifact_id} failed: ${res.status()} ${await res.text()}`,
    ).toBe(true);
    const report = (await res.json()) as { nodes_written: number };
    phase = "decoded";
    outcome = "success";
    return report;
  } finally {
    // Hand back the part of the budget the ingest did not use.
    if (bounded)
      info.setTimeout(info.timeout - INGEST_BUDGET_MS + (Date.now() - started));
    console.info(
      "[standalone-ingest-end]",
      JSON.stringify({
        project: info.project.name,
        title: info.title,
        retry: info.retry,
        repeatEachIndex: info.repeatEachIndex,
        artifact: declared.artifact,
        version: declared.version,
        elapsedMs: Math.round(performance.now() - monotonicStart),
        postMs: postMs === undefined ? undefined : Math.round(postMs),
        loadBefore,
        loadAfter: loadavg().slice(0, 2),
        timeoutBefore,
        timeoutAfter: info.timeout,
        phase,
        status,
        outcome,
      }),
    );
  }
}

/**
 * Writes a standalone dependency-free Rust crate under a fresh tmp dir.
 *
 * `tag` only names the tmp dir and the package, so a leaked tree is traceable
 * to the spec that made it.
 *
 * Made only in a test or hook (`beforeAll`), never as a spec file loads:
 * Playwright loads a spec in its runner and in every worker, and only the
 * worker that runs the file's tests runs its `afterAll`, so a tree made at load
 * is left behind by each of the others.
 */
export function makeStandaloneRepo(tag: string): StandaloneRepo {
  try {
    test.info();
  } catch {
    throw new Error(
      `makeStandaloneRepo("${tag}"): make the tree in a test or a beforeAll hook, never as the spec file loads; a tree made at load is never removed`,
    );
  }
  const dir = mkdtempSync(join(tmpdir(), `hylla-e2e-${tag}-`));
  writeFileSync(
    join(dir, "Cargo.toml"),
    `[package]\nname = "hylla_e2e_${tag.replace(/[^a-z0-9]+/gi, "_")}"\n` +
      `version = "0.1.0"\nedition = "2021"\npublish = false\n\n[workspace]\n\n[dependencies]\n`,
  );
  mkdirSync(join(dir, "src"), { recursive: true });
  const lib = join(dir, "src", "lib.rs");
  writeFileSync(lib, libSource(2));
  // The artifact outlives this tree: a later project or a retry ingests a new
  // tree into the same artifact, so the value must differ from every earlier
  // run's too, not only from this tree's.
  let changes = 0;
  return {
    path: dir,
    name: `hylla-e2e/${basename(dir)}`,
    change: () => {
      changes += 1;
      writeFileSync(lib, libSource(Date.now() * 1000 + changes));
    },
    remove: () => rmSync(dir, { recursive: true, force: true }),
  };
}
