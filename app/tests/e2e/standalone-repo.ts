import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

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
 * Writes a standalone dependency-free Rust crate under a fresh tmp dir.
 *
 * `tag` only names the tmp dir and the package, so a leaked tree is traceable
 * to the spec that made it.
 */
export function makeStandaloneRepo(tag: string): StandaloneRepo {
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
    change: () => {
      changes += 1;
      writeFileSync(lib, libSource(Date.now() * 1000 + changes));
    },
    remove: () => rmSync(dir, { recursive: true, force: true }),
  };
}
