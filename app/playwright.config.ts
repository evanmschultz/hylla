import { mkdirSync, readdirSync, rmSync } from "node:fs";
import path from "node:path";

import { defineConfig, devices } from "@playwright/test";

const isFe3bCanonicalRun = process.env.HYLLA_FE3B_CANONICAL_RUN === "1";

/** Loopback port the embeddings fixture answers on. */
const EMBEDDINGS_PORT = 4953;

/** Loopback port the Rust devserver binds (SPEC.md DES-154). */
const DEVSERVER_PORT = 4952;

/** Loopback port Vite binds (`strictPort`, vite.config.ts). */
const VITE_PORT = 1420;

/**
 * Adopt an already-bound server INSTEAD of starting the declared one. OPT-IN,
 * because a socket is not a declaration: an unattended run silently inheriting
 * a backend nobody declared gates on an unknown corpus, which is the
 * binding-less-Vite false-PASS (HYLLA.md §9) one layer out — wrong BACKEND
 * rather than wrong frontend. Iteration against a warm devserver stays one
 * variable away, and any spelling but `1` refuses.
 */
const reuseExistingServer = process.env.HYLLA_E2E_REUSE_SERVER === "1";

if (reuseExistingServer) {
  console.warn(
    `[hylla-e2e] DECLARED REUSE (HYLLA_E2E_REUSE_SERVER=1): whatever is already bound to ` +
      `${EMBEDDINGS_PORT}, ${DEVSERVER_PORT} or ${VITE_PORT} is adopted as-is. Its corpus is ` +
      `NOT necessarily the --seed-fixture one, so a green run evidences only that backend. ` +
      `Unset the variable for a self-started tier.`,
  );
}

/**
 * The arity the fixture answers at, and the corpus vector index width the
 * declaration below opens. Mirrors `hylla_test_support::FIXTURE_EMBEDDING_DIM`
 * across a language boundary that cannot share a constant; a divergence opens
 * the index at one width and answers at another, which fails loud at ingest.
 */
const EMBEDDINGS_DIM = 8;

/**
 * A loopback openai-compat `/v1/embeddings` route, so the tier needs no key and
 * no network. ARITY, NOT SEMANTICS: every vector is the same constant, so this
 * is a WIRE fixture and can never evidence embedding behaviour. Count follows
 * the posted `input` because the adapter sends a batch in one call and
 * hard-rejects a count mismatch.
 *
 * Inline rather than its own module: `webServer` takes a command, and the
 * devserver seeds BEFORE it binds, so this route must already answer by then.
 */
const embeddingsFixtureSource = `
const http = require("node:http");
const json = (res, status, body) => {
  const payload = JSON.stringify(body);
  res.writeHead(status, {
    "content-type": "application/json",
    "content-length": Buffer.byteLength(payload),
  });
  res.end(payload);
};
http.createServer((req, res) => {
  const chunks = [];
  req.on("data", (chunk) => chunks.push(chunk));
  req.on("end", () => {
    if (req.method !== "POST" || req.url !== "/v1/embeddings") {
      json(res, 404, { error: { message: "fixture serves POST /v1/embeddings only" } });
      return;
    }
    let count = null;
    try {
      const input = JSON.parse(Buffer.concat(chunks).toString("utf8")).input;
      if (Array.isArray(input)) count = input.length;
      else if (typeof input === "string") count = 1;
    } catch {
      count = null;
    }
    if (count === null) {
      json(res, 400, { error: { message: "request carried no decodable input" } });
      return;
    }
    json(res, 200, {
      object: "list",
      data: Array.from({ length: count }, () => ({
        object: "embedding",
        embedding: new Array(${EMBEDDINGS_DIM}).fill(0.5),
      })),
    });
  });
}).listen(${EMBEDDINGS_PORT}, "127.0.0.1");
`;

/**
 * The COMPLETE `models.embed_content` entry plus the provider route it names.
 * Hylla declares no default embedding route, so the devserver refuses to start
 * on any absent leaf — each one is its own typed reject, never a chosen value.
 *
 * `max_input_tokens` clears the largest node in `crates/hylla-model/src`
 * (13884 cl100k tokens, re-derived by bisecting this leaf against the
 * production pre-flight guard). `fallback_policy = "split"` defers rather than
 * splits, so one over-cap node aborts the whole seeding ingest — outgrowing the
 * cap fails loud instead of publishing a vector-less node.
 */
const embeddingsDeclarationEnv = {
  HYLLA_MODELS__EMBED_CONTENT__MODEL: "fixture/text-embedding-fixture",
  HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM: String(EMBEDDINGS_DIM),
  HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS: "32768",
  HYLLA_MODELS__EMBED_CONTENT__MARGIN: "0",
  HYLLA_MODELS__EMBED_CONTENT__TOKENIZER: "cl100k_base",
  HYLLA_MODELS__EMBED_CONTENT__FALLBACK_POLICY: "split",
  HYLLA_PROVIDERS__FIXTURE__BASE_URL: `http://127.0.0.1:${EMBEDDINGS_PORT}/v1`,
  HYLLA_PROVIDERS__FIXTURE__AUTH_MODE: "none",
  HYLLA_PROVIDERS__FIXTURE__TIMEOUT_MS: "30000",
  HYLLA_PROVIDERS__FIXTURE__CONNECT_TIMEOUT_MS: "5000",
};

/**
 * How many prior run directories survive. A trace is only useful while the
 * failure it captured is being chased, and keeping every one is a disk leak.
 */
const RETAINED_RUNS = 5;

const runsRoot = path.join(import.meta.dirname, "test-results");

/**
 * One directory per run. Playwright EMPTIES `outputDir` before each run, so a
 * shared one loses the previous failure's artifacts to the very next run —
 * scoping the dir to the run is what makes a trace outlive the run after it.
 * Per-run freshness stops depending on that wipe as a side effect: the
 * directory is new, so no earlier run's state is in it to begin with.
 *
 * Minted ONCE in the runner process and carried to the workers through the
 * environment. Workers re-import this file, so a stamp derived fresh here
 * would differ per worker and split one run across several directories.
 *
 * `.last-run.json` lands here too, so `--last-failed` reaches only the run
 * that wrote it.
 */
const runId =
  process.env.HYLLA_E2E_RUN_ID ?? `run-${new Date().toISOString().replace(/[:.]/g, "-")}`;
const mintedRunId = process.env.HYLLA_E2E_RUN_ID === undefined;
process.env.HYLLA_E2E_RUN_ID = runId;

const runDir = path.join(runsRoot, runId);

if (mintedRunId) {
  // Ahead of `webServer`, which writes the settings db below into it.
  mkdirSync(runDir, { recursive: true });
  for (const stale of readdirSync(runsRoot)
    .filter((entry) => entry.startsWith("run-"))
    .sort()
    .slice(0, -RETAINED_RUNS)) {
    rmSync(path.join(runsRoot, stale), { recursive: true, force: true });
  }
}

/**
 * The `settings.db` the devserver serves and `globalSetup` seeds kanban events
 * into. Lives in the run directory, so a run never reads another run's events
 * and nothing needs deleting out from under an open connection.
 *
 * Exported through the environment because `globalSetup` and the workers read
 * it there; unset means no live kanban leg, which the spec self-skips on.
 */
const settingsDbPath = path.join(runDir, "e2e-settings.db");
process.env.HYLLA_SETTINGS_DB = settingsDbPath;

/**
 * Playwright e2e harness (FE0e). Starts its own embeddings fixture, Rust
 * devserver (:4952) and Vite dev server (:1420, strictPort per
 * vite.config.ts), so the tier gates with no operator setup — never a
 * binding-less static build, whose empty state is a silent false-PASS
 * (HYLLA.md §9). Playwright launches each `webServer` detached and tears it
 * down with a process-GROUP SIGKILL, so `cargo run`'s devserver child dies
 * with it rather than holding :4952 for the next run.
 *
 * Reuse is off unless declared, so a stray listener aborts the run by name
 * instead of being adopted.
 */
export default defineConfig({
  testDir: "./tests/e2e",
  outputDir: isFe3bCanonicalRun ? "../.hylla/fe3b-evidence" : runDir,
  // Seeds the kanban corpus ONCE before all projects fork — kanban_demo mints
  // deterministic EventIds, so concurrent seeders on one settings.db collide on
  // the append-only PK (see tests/global-setup.ts). Runs after the devserver is
  // up, so it seeds the db that server already serves.
  globalSetup: "./tests/global-setup.ts",
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  repeatEach: isFe3bCanonicalRun ? 3 : 1,
  reporter: "list",
  use: {
    baseURL: "http://localhost:1420",
    // Recorded on a test's FIRST run, kept only where that run FAILED. The
    // evidence needs no retry to exist, so obtaining it never turns an
    // intermittent red green — a retry-gated mode captures nothing at all
    // wherever `retries` is 0, which is every local run.
    //
    // Screenshots off: recording is paid by every test, passing ones included,
    // and the filmstrip is the expensive half. This suite already saturates
    // the CPU and its live flakes are timeouts, so overhead here buys more of
    // the failures it is meant to explain. DOM snapshots, network and sources
    // stay on — they are what a timeout is read from.
    trace: {
      mode: "retain-on-first-failure",
      screenshots: false,
      snapshots: true,
      sources: true,
    },
  },
  // Ordered: entries start one at a time, each ready before the next. The
  // devserver seeds through the real ingest path BEFORE it binds, so it dials
  // embeddings while the fixture must already answer, and Vite must not be
  // waited on first or a devserver build stall reads as a Vite timeout.
  webServer: [
    {
      command: `node -e '${embeddingsFixtureSource}'`,
      // Port, not url: a readiness GET is off the one route this fixture
      // serves, and answering it would weaken the method/path check.
      port: EMBEDDINGS_PORT,
      reuseExistingServer,
      timeout: 15_000,
    },
    {
      command:
        "cargo run -p hylla-fe-api --features devserver --bin devserver -- " +
        `--seed-fixture --settings-db "${settingsDbPath}"`,
      cwd: "..",
      // Corpus-scope stats: 200 only once the seeding ingest has landed, so
      // readiness means POPULATED, never merely bound.
      url: `http://127.0.0.1:${DEVSERVER_PORT}/graph_stats`,
      env: embeddingsDeclarationEnv,
      // Covers a cold cargo build of the devserver binary.
      timeout: 900_000,
      reuseExistingServer,
    },
    {
      command: "pnpm dev",
      url: `http://localhost:${VITE_PORT}`,
      reuseExistingServer,
      timeout: 30_000,
    },
  ],
  projects: [
    {
      name: "mobile-375x667",
      use: { ...devices["Desktop Chrome"], viewport: { width: 375, height: 667 } },
    },
    {
      name: "tablet-768x1024",
      use: { ...devices["Desktop Chrome"], viewport: { width: 768, height: 1024 } },
    },
    {
      name: "desktop-1280x800",
      use: { ...devices["Desktop Chrome"], viewport: { width: 1280, height: 800 } },
    },
  ],
});
