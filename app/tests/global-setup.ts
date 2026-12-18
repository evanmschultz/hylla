import { execFileSync } from "node:child_process";
import { rmSync } from "node:fs";
import path from "node:path";
import type { FullConfig } from "@playwright/test";
import { BACKEND_URL } from "./e2e/backend";
import { workWrites } from "./e2e/work-writes";
import {
  type CargoBinary,
  DEVSERVER,
  KANBAN_DEMO,
  pinnedBinary,
} from "./e2e-bins";
import { backendEnv } from "./e2e-data";
import { fixtureFailure } from "./fixture-bound";
import { watchPageServerForRun } from "./page-server-watch";
import { ViteWarmupOwner } from "./vite-warm-entry";

/**
 * Per-stream ceiling on the seeder's captured output.
 *
 * Node caps `execFileSync` capture PER STREAM and, on overflow, KILLS the child
 * and hands back only the HEAD — so the final error or panic, the one byte this
 * capture exists to preserve, is exactly what is lost. Measured on the Node in
 * use: the default is 1 MiB, and a 3 MiB child lost its tail with no notice.
 * 8 MiB clears a verbose seeder run while staying a real bound: an unbounded
 * capture lets a looping child exhaust the runner's memory.
 * Overflow is ANNOUNCED by {@link runSeeder}; a silent cap breaks the fail-loud rule.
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
 * Both run the run's pinned binaries, never `cargo run`: a build here would
 * re-create cargo's own copy of the devserver under every worker spawning it.
 *
 * @param label - failure-message prefix; the only caller-supplied text.
 * @throws Error from the first step that fails, per {@link runPinned}.
 */
export function runSeeder(
  label: string,
  settingsDb: string,
  workDb: string,
  cwd: string,
): void {
  const env = backendEnv(path.dirname(workDb));
  if (settingsDb !== env.HYLLA_SETTINGS_DB || workDb !== env.HYLLA_WORK_DB) {
    throw new Error(
      "Both seed databases must belong to the run's data folder.",
    );
  }
  runPinned(`${label} (kanban_demo)`, KANBAN_DEMO, [settingsDb], cwd, env);
  runPinned(
    `${label} (project)`,
    DEVSERVER,
    ["--project-logged-runs", "--settings-db", settingsDb, "--work-db", workDb],
    cwd,
    env,
  );
}

/**
 * Runs one pinned binary to completion.
 *
 * Captures the child's streams so a FAILURE carries what the child actually
 * said: a discarded stderr is unrecoverable afterwards, and without it a red
 * cannot distinguish a panic from a timeout. Captured, NEVER printed: a green
 * run stays as quiet as it was.
 *
 * @throws Error naming the exit status and the child's own bytes, plus an
 * explicit truncation notice when — and only when — the bound bit.
 */
function runPinned(
  label: string,
  binary: CargoBinary,
  args: string[],
  cwd: string,
  env: NodeJS.ProcessEnv,
): void {
  const executable = pinnedBinary(binary);
  try {
    execFileSync(executable, args, {
      cwd,
      env: { ...env, SHELL: undefined },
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
    // byte-identical, so a short error gains no notice it has not earned.
    const truncated =
      failed.code === "ENOBUFS"
        ? `\n[TRUNCATED: child exceeded the ${SEED_CAPTURE_LIMIT_BYTES}-byte per-stream capture limit and was killed; the TAIL, including any final error, is MISSING]`
        : "";
    throw new Error(
      `${label} failed (exit ${failed.status ?? "none"}, ${executable}); subprocess said:\n${said}${truncated}`,
      { cause },
    );
  }
}

/** Setup's own bound on the devserver's first board read. */
const BOARD_READ_BOUND_MS = 30_000;

/**
 * Reads the board once from the devserver the specs read, so its first board
 * read is paid here and not inside the first test's time. A refusal or a
 * timeout fails setup by name: a board the devserver cannot serve fails every
 * board spec anyway.
 */
async function warmBoardRead(): Promise<void> {
  const url = `${BACKEND_URL}/kanban_board`;
  let res: Response;
  try {
    res = await fetch(url, {
      signal: AbortSignal.timeout(BOARD_READ_BOUND_MS),
    });
  } catch (cause) {
    throw new Error(`setup board read: GET ${url} failed`, { cause });
  }
  // Drained, so the connection is released before the workers start.
  const body = await res.text();
  if (!res.ok)
    throw new Error(
      `setup board read: GET ${url} → ${res.status}: ${body.slice(0, 2000)}`,
    );
}

/** Setup's own bound on each lazy page module's first compile. */
const PAGE_MODULE_BOUND_MS = 30_000;

/** Modules Vite compiles only when a page first asks for them. */
const LAZY_PAGE_MODULES = [
  "/settings.html",
  "/src/settings/SettingsApp.tsx",
  "/src/features/kanban/KanbanPage.tsx",
] as const;

/**
 * Requests the settings page and the lazy board once per desktop origin, so
 * their first compile is paid here and not inside the first test's time.
 * Runs only after the warm entry has the shell ready: a server-start warmup
 * competes with the cold dependency scan and the first page load, and pushes
 * that load past its bound. A refusal or a timeout fails setup by name.
 */
async function warmLazyPageModules(origin: string): Promise<void> {
  for (const modulePath of LAZY_PAGE_MODULES) {
    const url = new URL(modulePath, origin).href;
    let res: Response;
    try {
      res = await fetch(url, {
        signal: AbortSignal.timeout(PAGE_MODULE_BOUND_MS),
      });
    } catch (cause) {
      throw new Error(`setup page module warm: GET ${url} failed`, { cause });
    }
    // Drained, so the connection is released before the workers start.
    const body = await res.text();
    if (!res.ok)
      throw new Error(
        `setup page module warm: GET ${url} → ${res.status}: ${body.slice(0, 2000)}`,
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
 * here would have no target. `cwd` = workspace root (parent of `app/`), the same
 * cwd `cargo run` gave the seeders.
 *
 * This seeds the base corpus for EVERY project, so a discarded stderr fails the
 * whole run with no diagnostic and nothing can recover it — {@link runPinned}
 * owns that capture and its bound.
 *
 * @returns the global teardown: it removes the run's pinned binaries, which are
 * large and are no evidence of anything once the run is over.
 */
export default async function globalSetup(
  config: FullConfig,
): Promise<() => void> {
  const binDir = process.env.HYLLA_E2E_BIN_DIR;
  let stopWatch = (): void => {};
  const teardown = () => {
    // The run is over: its page server's failure is no longer waited for.
    stopWatch();
    if (binDir) rmSync(binDir, { recursive: true, force: true });
  };
  const settingsDb = process.env.HYLLA_SETTINGS_DB;
  const workDb = process.env.HYLLA_WORK_DB;
  const pageServerFailure = process.env.XTASK_E2E_PAGE_SERVER_FAILURE;
  try {
    // This run owns the watch from here to its teardown; the runner
    // interrupts itself when its page server's supervisor leaves a failure.
    if (pageServerFailure) stopWatch = watchPageServerForRun(pageServerFailure);
    if (settingsDb && workDb) {
      runSeeder(
        "kanban seed",
        settingsDb,
        workDb,
        path.resolve(process.cwd(), ".."),
      );
      // Concurrent first opens can collide while seeding shipped settings rows.
      // One board read in the same session loads serve's binary and its first
      // read of the work graph here, so the first test does not pay for them.
      workWrites([["hylla_board_get", {}]]);
      await warmBoardRead();
    }
    // A built page has no dev module graph to warm, and its `/src/` paths
    // do not exist (`HYLLA_E2E_BUILT_PAGE`, `playwright.config.ts`).
    if (process.env.HYLLA_E2E_BUILT_PAGE === "1") return teardown;
    const origins = new Set(
      config.projects.map((project) => project.use.baseURL),
    );
    const warmup = new ViteWarmupOwner();
    let failure: unknown;
    try {
      const ready: string[] = [];
      for (const origin of origins) {
        if (!origin)
          throw new Error("Vite warm-entry needs the project's baseURL");
        await warmup.warm(origin);
        ready.push(origin);
      }
      // Every project shares the desktop server's baseURL; the phone server
      // is per worker and serves neither module, so it is never warmed here.
      for (const origin of ready) await warmLazyPageModules(origin);
    } catch (error) {
      failure = error;
    }
    try {
      await warmup.close();
    } catch (error) {
      failure =
        failure === undefined
          ? error
          : new AggregateError(
              [failure, error],
              "Vite setup and owner cleanup failed",
            );
    }
    if (failure !== undefined)
      throw fixtureFailure("Vite setup failed", failure);
    return teardown;
  } catch (error) {
    teardown();
    throw error;
  }
}
