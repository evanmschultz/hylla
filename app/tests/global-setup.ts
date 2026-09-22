import { execFileSync } from "node:child_process";
import path from "node:path";

import type { FullConfig } from "@playwright/test";

/**
 * Per-stream ceiling on the seeder's captured output.
 *
 * Node caps `execFileSync` capture PER STREAM and, on overflow, KILLS the child
 * and hands back only the HEAD — so the final compiler error or panic, the one
 * byte this capture exists to preserve, is exactly what is lost. Measured on the
 * Node in use: the default is 1 MiB, and a 3 MiB child lost its tail with no
 * notice. 8 MiB clears a verbose cargo run while staying a real bound: an
 * unbounded capture lets a looping child exhaust the runner's memory.
 * Overflow is ANNOUNCED by {@link runSeeder}; a silent cap is HYLLA.md §1.
 */
const SEED_CAPTURE_LIMIT_BYTES = 8 * 1024 * 1024;

/**
 * Seeds kanban runs out-of-process: `kanban_demo` drives real engine runs into
 * `settingsDb`'s event log, then the devserver's `--project-logged-runs` projects
 * every run `workDb` lacks through the runtime's own projection. The board reads
 * only the work graph, so a run logged but not projected never shows.
 *
 * ONE implementation for both seed sites — globalSetup's base seed and the
 * spec's mid-test re-seed — so the capture bound and its truncation notice
 * cannot drift apart between them; a per-site copy drops the bound on one side.
 *
 * @param label - failure-message prefix; the only caller-supplied text.
 * @throws Error from the first step that fails, per {@link runCargo}.
 */
export function runSeeder(
  label: string,
  settingsDb: string,
  workDb: string,
  cwd: string,
): void {
  runCargo(
    `${label} (kanban_demo)`,
    [
      "run",
      "-p",
      "hylla-workflow",
      "--example",
      "kanban_demo",
      "--",
      settingsDb,
    ],
    cwd,
  );
  // Same package, features and bin as the webServer entry, so the running
  // server's binary is reused rather than rebuilt under it.
  runCargo(
    `${label} (project)`,
    [
      "run",
      "-p",
      "hylla-fe-api",
      "--features",
      "devserver",
      "--bin",
      "devserver",
      "--",
      "--project-logged-runs",
      "--settings-db",
      settingsDb,
      "--work-db",
      workDb,
    ],
    cwd,
  );
}

/**
 * Runs one cargo child to completion.
 *
 * Captures the child's streams so a FAILURE carries what the child actually
 * said: a discarded stderr is unrecoverable afterwards, and without it a red
 * cannot distinguish a build error from a panic from a timeout. Captured, NEVER
 * printed: a green run stays as quiet as it was.
 *
 * @throws Error naming the exit status and the child's own bytes, plus an
 * explicit truncation notice when — and only when — the bound bit.
 */
function runCargo(label: string, argv: string[], cwd: string): void {
  try {
    execFileSync("cargo", argv, {
      cwd,
      stdio: ["ignore", "pipe", "pipe"],
      timeout: 300_000,
      maxBuffer: SEED_CAPTURE_LIMIT_BYTES,
    });
  } catch (cause) {
    // Only the child's OWN streams — never the environment it ran with, which
    // carries the devserver's declaration and may carry a key.
    const failed = cause as {
      status?: number | null;
      code?: string;
      stdout?: Buffer | null;
      stderr?: Buffer | null;
    };
    const said =
      `${failed.stderr?.toString() ?? ""}${failed.stdout?.toString() ?? ""}`.trim();
    // ENOBUFS is the ONLY overflow signal; every other failure keeps the message
    // byte-identical, so a short cargo error gains no notice it has not earned.
    const truncated =
      failed.code === "ENOBUFS"
        ? `\n[TRUNCATED: child exceeded the ${SEED_CAPTURE_LIMIT_BYTES}-byte per-stream capture limit and was killed; the TAIL, including any final error, is MISSING]`
        : "";
    throw new Error(
      `${label} failed (exit ${failed.status ?? "none"}); subprocess said:\n${said}${truncated}`,
      { cause },
    );
  }
}

/**
 * Playwright globalSetup — seeds the kanban corpus EXACTLY ONCE, before any
 * project spawns. WHY here and not per-test: `kanban_demo`
 * mints deterministic `EventId`s (ms + per-generator counter, ZERO entropy —
 * `event.rs:221-248`) and the log's append-only PK collides if two seeders
 * writing the SAME `settings.db` mint in the same millisecond
 * (`event.rs:386-391` "ONE emitter per settings.db"). With `fullyParallel` × 3
 * viewport projects, a per-test seed would run up to 3 concurrent seeders on one
 * db — a latent CI-flake by construction. globalSetup runs in a SINGLE node
 * process before the workers fork, so the base seed can never race itself.
 *
 * Gated on `HYLLA_SETTINGS_DB` and `HYLLA_WORK_DB`: both set = this owns the
 * single authoritative seed of the live devserver's dbs; either unset = the orch
 * pre-seeded out-of-band and the kanban live-update leg self-skips, so seeding
 * here would have no target. `cwd` = workspace root (parent of `app/`) so cargo
 * resolves the crates.
 *
 * This seeds the base corpus for EVERY project, so a discarded stderr fails the
 * whole run with no diagnostic and nothing can recover it — {@link runCargo}
 * owns that capture and its bound.
 */
export default function globalSetup(_config: FullConfig): void {
  const settingsDb = process.env.HYLLA_SETTINGS_DB;
  const workDb = process.env.HYLLA_WORK_DB;
  if (!settingsDb || !workDb) return;
  runSeeder(
    "kanban seed",
    settingsDb,
    workDb,
    path.resolve(process.cwd(), ".."),
  );
}
