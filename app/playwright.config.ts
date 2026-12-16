import { mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { defineConfig, devices } from "@playwright/test";
import embeddingsDeclarationEnv from "./tests/e2e/fixtures/embedding-declaration.json" with {
  type: "json",
};
import {
  buildAndPin,
  DEVSERVER,
  isListing,
  neverCompiles,
  PINNED_BINARIES,
  PREBUILT_DIR_VAR,
  type PrebuildPlan,
  pinnedBinary,
  pinPrebuilt,
  prebuildPlan,
} from "./tests/e2e-bins";
import { armDeclaredCapture, E2E_TRACE } from "./tests/e2e-failure-evidence";
import {
  claimRun,
  openRootFor,
  prepareOpenRoot,
  RETAINED_FAILED_RUNS,
  RETAINED_RUNS,
  sweepRuns,
} from "./tests/e2e-open-root";
import {
  assertSlotsDisjoint,
  cargoTargetDir,
  declaredScratchRoot,
  type PortSet,
  readCheckout,
  resolvePortOffset,
} from "./tests/e2e-ports";

const isFe3bCanonicalRun = process.env.HYLLA_FE3B_CANONICAL_RUN === "1";

const embeddingsBaseUrl = new URL(
  embeddingsDeclarationEnv.HYLLA_PROVIDERS__FIXTURE__BASE_URL,
);

/** The pinned ports every offset shifts. */
const BASE_PORTS: PortSet = {
  embeddings: Number(embeddingsBaseUrl.port),
  devserver: 4952,
  vite: 1420,
};
assertSlotsDisjoint(BASE_PORTS);

const checkout = readCheckout(import.meta.dirname);

/**
 * Shifts EVERY port this tier binds by one integer, so a worktree lane can run
 * the suite against a backend built from ITS OWN branch while another lane
 * holds the pinned ones.
 *
 * ONE knob for all three, because they are not independent: the devserver dials
 * embeddings and the browser dials the devserver, so a per-port override lets a
 * run bind its own frontend against somebody else's corpus — the wrong-BACKEND
 * false-PASS the reuse flag below already warns about. A single offset cannot
 * express that state.
 *
 * Explicit wins. Unset, the primary checkout keeps the pinned ports and any
 * other worktree claims a free slot (`tests/e2e-ports.ts`). Exported so the
 * workers, which re-import this file, reuse the runner's claim instead of
 * claiming their own.
 */
const resolvedOffset = await resolvePortOffset(
  process.env,
  checkout,
  BASE_PORTS,
);
const PORT_OFFSET = resolvedOffset.offset;
process.env.HYLLA_E2E_PORT_OFFSET = String(PORT_OFFSET);

/**
 * Where a scratch root is declared, every cargo build lands under it, a
 * worktree in its own dir there, so two lanes never queue on one target dir's
 * build lock; a declared root that does not resolve fails here, before any
 * build. With none declared, cargo builds where it would. Exported so every
 * cargo child — webServer, globalSetup, specs — inherits it.
 */
const targetDir = cargoTargetDir(checkout, process.env, () =>
  declaredScratchRoot(process.env),
);
if (targetDir !== undefined) process.env.CARGO_TARGET_DIR = targetDir;

/** A cold build of the devserver under lock contention; matches its old webServer bound. */
const PREBUILD_TIMEOUT_MS = 900_000;

/** Loopback address the embeddings fixture answers on. */
const EMBEDDINGS_HOST = embeddingsBaseUrl.hostname;
const EMBEDDINGS_PORT = BASE_PORTS.embeddings + PORT_OFFSET;
const EMBEDDINGS_ROUTE = `${embeddingsBaseUrl.pathname.replace(/\/$/, "")}/embeddings`;

/** Loopback port the Rust devserver binds. */
const DEVSERVER_PORT = BASE_PORTS.devserver + PORT_OFFSET;

/** Loopback port Vite binds (`strictPort`, vite.config.ts). */
const VITE_PORT = BASE_PORTS.vite + PORT_OFFSET;

/** The devserver address every leg must agree on: bind, browser and specs. */
const DEVSERVER_ADDR = `127.0.0.1:${DEVSERVER_PORT}`;
process.env.HYLLA_FE_API_ADDR = DEVSERVER_ADDR;

/**
 * The page origin, for specs that spawn their OWN devserver (Em4f) and
 * must therefore widen its CORS allowlist themselves — the bin's undeclared
 * allowlist is the pinned :1420 pair and refuses mutating requests from
 * anywhere else.
 */
process.env.HYLLA_E2E_VITE_ORIGIN = `http://localhost:${VITE_PORT}`;

/**
 * Adopt an already-bound server INSTEAD of starting the declared one. OPT-IN,
 * because a socket is not a declaration: an unattended run silently inheriting
 * a backend nobody declared gates on an unknown corpus, which is the
 * binding-less-Vite false-PASS one layer out — wrong BACKEND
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
 * The fixture arity comes from the declaration artifact so the endpoint and
 * corpus vector index cannot open at different widths.
 */
const EMBEDDINGS_DIM = Number(
  embeddingsDeclarationEnv.HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM,
);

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
    if (req.method !== "POST" || req.url !== ${JSON.stringify(EMBEDDINGS_ROUTE)}) {
      json(res, 404, { error: { message: ${JSON.stringify(
        `fixture serves POST ${EMBEDDINGS_ROUTE} only`,
      )} } });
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
}).listen(${EMBEDDINGS_PORT}, ${JSON.stringify(EMBEDDINGS_HOST)});
`;

/**
 * Where `E2E_PROTOCOL_CAPTURE=1` is declared, every worker this config
 * starts records Playwright's protocol log for its current test, kept only when
 * that test fails (`tests/e2e/protocol-capture.ts`): a cut or garbled browser
 * message is read from the bytes, not guessed. Declared by the runs that exist
 * to explain a failure; an armed run prints so on its first line.
 */
armDeclaredCapture(process.env);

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
  process.env.HYLLA_E2E_RUN_ID ??
  `run-${new Date().toISOString().replace(/[:.]/g, "-")}`;
const mintedRunId = process.env.HYLLA_E2E_RUN_ID === undefined;
process.env.HYLLA_E2E_RUN_ID = runId;

const runDir = path.join(runsRoot, runId);
/**
 * Where the page server's supervisor leaves its failure. The run's global
 * setup watches it and the runner interrupts itself
 * (`tests/page-server-watch.ts`). A caller such as the gate may name its own
 * path; a file already there refuses the run.
 */
const pageServerFailure =
  process.env.XTASK_E2E_PAGE_SERVER_FAILURE ??
  path.join(runDir, "page-server-failure.json");
process.env.XTASK_E2E_PAGE_SERVER_FAILURE = pageServerFailure;

/**
 * The one folder the devserver treats as open, as the desktop treats a folder
 * the person opened: a new attachment anywhere else is refused, so
 * a spec that adds files makes its projects in here. In the system's temporary
 * folder, under a parent of this checkout's own, so the sweep below never
 * reaches a folder another checkout's live run is using
 * (`tests/e2e-open-root.ts`).
 */
const openRoot = openRootFor(checkout.toplevel, tmpdir(), runId);
process.env.HYLLA_E2E_OPEN_DIR = openRoot;

/**
 * Where this run's pinned binaries live. NOT in the run dir: Playwright empties
 * `outputDir` after this file loads and before any server starts, which would
 * delete them. Keyed by run id; the sweep keeps them while their run is kept.
 */
const pinnedBinsRoot = path.join(runsRoot, "pinned-bins");
const pinnedBinDir = path.join(pinnedBinsRoot, runId);
process.env.HYLLA_E2E_BIN_DIR = pinnedBinDir;

/**
 * Decided once, in the runner, before anything is made or built. Workers carry
 * the runner's run id, so they reach "none" and reuse its pinned binaries.
 */
const listing = isListing(process.argv);
const prebuild: PrebuildPlan = mintedRunId
  ? prebuildPlan({
      listing,
      prebuiltDir: process.env[PREBUILT_DIR_VAR],
      neverCompiles: neverCompiles(checkout.toplevel),
    })
  : { kind: "none" };
if (prebuild.kind === "refuse") {
  // One plain line, not a stack: the fix is a variable, not a code fault.
  console.error(prebuild.message);
  process.exit(1);
}

// A listing starts no server, so it makes, sweeps and builds nothing.
if (prebuild.kind !== "none") {
  // Ahead of `webServer`, which writes the settings db below into it.
  mkdirSync(runDir, { recursive: true });
  mkdirSync(pinnedBinsRoot, { recursive: true });
  claimRun(runsRoot, runId);
  const prepared = prepareOpenRoot({
    toplevel: checkout.toplevel,
    tmp: tmpdir(),
    runId,
  });
  if (prepared !== openRoot) {
    throw new Error(
      `[hylla-e2e] open folder made at ${prepared}, but the run declares ${openRoot}`,
    );
  }
  // Every way of starting a run loads this config, so the bound holds for all of them.
  sweepRuns(runsRoot, RETAINED_RUNS, RETAINED_FAILED_RUNS, [
    pinnedBinsRoot,
    path.dirname(openRoot),
  ]);
  console.log(
    `[hylla-e2e] ports: embeddings ${EMBEDDINGS_PORT}, devserver ${DEVSERVER_PORT}, ` +
      `vite ${VITE_PORT} (offset ${PORT_OFFSET}, ${resolvedOffset.source}` +
      `${resolvedOffset.claim ? `, sentinel ${resolvedOffset.claim.sentinel}` : ""}); ` +
      `CARGO_TARGET_DIR=${process.env.CARGO_TARGET_DIR ?? "(cargo's default)"}`,
  );
  prebuildCargoChildren(prebuild);
}

/**
 * Gets every cargo binary a real run will start, ONCE, before any server or
 * worker starts, and exports the path of a pinned copy of each. Nothing in the
 * run invokes cargo after this: every spawn, seed and server runs the copy
 * (`tests/e2e-bins.ts` says why a copy and not cargo's own path).
 * `prebuildPlan` decides whether the copies come from `PREBUILT_DIR_VAR`'s
 * folder or from a build. A listing gets none, and a checkout marked
 * never-compile refuses before this rather than build.
 *
 * Out here, too, because the package-cache lock is global to the machine: a
 * cold build can queue behind another lane's cargo for minutes, and inside a
 * webServer that wait would surface as a readiness timeout that looks like an
 * FE failure. Here it is a named build step with cargo's own "Blocking waiting
 * for file lock" lines in view.
 */
function prebuildCargoChildren(
  plan: Extract<PrebuildPlan, { kind: "pin" | "build" }>,
): void {
  if (plan.kind === "pin") {
    const prebuilt = plan.prebuiltDir;
    for (const binary of PINNED_BINARIES) {
      process.env[binary.envVar] = pinPrebuilt(binary, prebuilt, pinnedBinDir);
      console.log(
        `[hylla-e2e] pinned ${binary.name} from ${PREBUILT_DIR_VAR}=${prebuilt}, no cargo: ` +
          `${binary.envVar}=${process.env[binary.envVar]}`,
      );
    }
    return;
  }
  for (const binary of PINNED_BINARIES) {
    console.log(
      `[hylla-e2e] prebuilding ${binary.name}: cargo ${binary.buildArgs.join(" ")}`,
    );
    try {
      process.env[binary.envVar] = buildAndPin(
        binary,
        pinnedBinDir,
        path.resolve(import.meta.dirname, ".."),
        PREBUILD_TIMEOUT_MS,
      );
    } catch (cause) {
      throw new Error(
        `[hylla-e2e] prebuild of ${binary.name} failed or ran past ${PREBUILD_TIMEOUT_MS}ms — ` +
          `a BUILD failure, not an FE one; cargo's output is above.`,
        { cause },
      );
    }
    console.log(
      `[hylla-e2e] pinned ${binary.name}: ${binary.envVar}=${process.env[binary.envVar]}`,
    );
  }
}

/**
 * `HYLLA_E2E_BUILT_PAGE=1` serves a production build with React's profiling
 * renderer (`vite.config.ts`) in place of the Vite dev server, so a measuring
 * probe reads React's render times without dev-build costs. The suite's specs
 * assume the dev server, so this run takes only `zz-` probe specs. Never set it
 * with `playwright.quiet.config.ts`: that config copies this page server and
 * keeps its own spec list, so nothing there refuses the suite's specs.
 */
const builtPage = process.env.HYLLA_E2E_BUILT_PAGE === "1";
const BUILT_PAGE_SPECS = /(^|[\\/])zz-[^\\/]*\.spec\.ts$/;
const node = JSON.stringify(process.execPath);
const builtPageCommand =
  `${node} node_modules/vite/bin/vite.js build && ` +
  `${node} tests/page-server.mjs ${node} --no-turbo-fast-api-calls node_modules/vite/bin/vite.js preview --port ${VITE_PORT} --strictPort`;

/**
 * The data dir the devserver declares. Ingest is language-server-first, and a
 * server is rooted at a COPY under this dir rather than at the checkout it is
 * reading — a server writes into the tree it is rooted at. Undeclared, the
 * devserver holds no root and any ingest of a served language refuses, which
 * takes `--seed-fixture` and therefore the whole tier down.
 *
 * Under the run dir, so a run never adopts the developer's real state and the
 * copies go with the run's artifacts.
 */
const dataDirPath = path.join(runDir, "hylla-data");

/**
 * The `settings.db` the devserver serves and `globalSetup` seeds kanban events
 * into: the data dir's own, the one a `hylla` command run against that dir
 * reads and writes, as the desktop and its sessions share one root's settings.
 * A session a spec starts with the CLI is then on the board the screen reads.
 * Inside the run directory, so a run never reads another run's events and
 * nothing needs deleting out from under an open connection.
 *
 * Exported through the environment because `globalSetup` and the workers read
 * it there; unset means no live kanban leg, which the spec self-skips on.
 */
const settingsDbPath = path.join(dataDirPath, "settings.db");
process.env.HYLLA_SETTINGS_DB = settingsDbPath;

/**
 * The `work.db` the kanban board reads. Without it the devserver's work graph
 * is in-memory, so no out-of-process projection could ever reach the board.
 *
 * Inside the data dir, at the name that dir resolves: the devserver REFUSES a
 * `--work-db` naming any other file, because a run resumed under a declared
 * data dir projects into that dir's work graph and a board reading elsewhere
 * would never show it.
 */
const workDbPath = path.join(dataDirPath, "work.db");
process.env.HYLLA_WORK_DB = workDbPath;

/** The Chromium viewports every spec runs at unless it narrows itself. */
export const CHROMIUM_VIEWPORTS = [
  { name: "mobile-375x667", width: 375, height: 667 },
  { name: "tablet-768x1024", width: 768, height: 1024 },
  { name: "desktop-1280x800", width: 1280, height: 800 },
] as const;

/**
 * Specs whose subject is a board that holds still. A run shares one board, and
 * the rest of the suite writes it several times a second, so no still moment
 * comes while it runs. This config never runs them;
 * `playwright.quiet.config.ts` does, in a run of their own, against a board
 * only they write.
 */
export const QUIET_BOARD_SPECS = /board-poll\.spec\.ts$/;

// This case needs a stale list, not a board updated by the next poll.
export const STALE_BOARD_CASE = /the session list survives careless use:/;

/**
 * The worker count: PLAYWRIGHT_WORKERS when set, else Playwright's own default
 * (half the cores). The optional declaration lets a caller bound its workers
 * when sharing the machine. Anything but a whole number of 1 or more fails
 * before a worker starts. `--workers` outranks it.
 */
function declaredWorkers(
  raw = process.env.PLAYWRIGHT_WORKERS,
): number | undefined {
  if (raw === undefined || raw === "") return undefined;
  if (!/^[1-9][0-9]*$/.test(raw)) {
    throw new Error(
      `PLAYWRIGHT_WORKERS=${JSON.stringify(raw)} is not a whole number of 1 or more`,
    );
  }
  return Number(raw);
}

/**
 * Playwright e2e harness (FE0e). Starts its own embeddings fixture, Rust
 * devserver (:4952) and Vite dev server (:1420, strictPort per
 * vite.config.ts), so the tier gates with no operator setup — never a
 * binding-less static build, whose empty state is a silent false-PASS.
 * Playwright launches each `webServer` detached and tears it
 * down with a process-GROUP SIGKILL, so a devserver the command's shell
 * started dies with it rather than holding :4952 for the next run.
 *
 * Reuse is off unless declared, so a stray listener aborts the run by name
 * instead of being adopted.
 */
export default defineConfig({
  testDir: "./tests/e2e",
  outputDir: isFe3bCanonicalRun ? "../.hylla/fe3b-evidence" : runDir,
  // Seeds the kanban runs ONCE before all projects fork — kanban_demo mints
  // deterministic EventIds, so concurrent seeders on one settings.db collide on
  // the append-only PK (see tests/global-setup.ts). Runs after the devserver is
  // up, so it seeds and projects into the dbs that server already serves.
  globalSetup: "./tests/global-setup.ts",
  fullyParallel: true,
  workers: declaredWorkers(),
  grepInvert: STALE_BOARD_CASE,
  forbidOnly: true,
  retries: process.env.CI ? 1 : 0,
  repeatEach: isFe3bCanonicalRun ? 3 : 1,
  reporter: "list",
  use: {
    baseURL: `http://localhost:${VITE_PORT}`,
    trace: E2E_TRACE,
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
      // `--allow-origin`: the bin's undeclared CORS allowlist is the pinned
      // :1420 pair, and it refuses only MUTATING methods — so an offset run
      // without this serves every GET and fails every POST, which presents as
      // a broken FEATURE (the graph's `/graph_view`) rather than a CORS
      // refusal. Declared only when offset, leaving the pinned tier untouched.
      // A listing never starts this server and pins no binary, so its
      // command only names one.
      // The fixture must never read embedding keys from the developer's login shell.
      command:
        `env -u SHELL ${JSON.stringify(listing ? DEVSERVER.name : pinnedBinary(DEVSERVER))} ` +
        // The fixture dir is named: a prebuilt devserver was compiled in another
        // checkout, and its built-in path is that checkout's, not this one's.
        `--seed-fixture --seed-fixture-dir fixtures/e2e-seed ` +
        `--seed-concepts fixtures/e2e-seed-concepts.json ` +
        `--seed-board fixtures/e2e-seed-board.json ` +
        `--settings-db "${settingsDbPath}" --work-db "${workDbPath}" ` +
        `--open-folder "${openRoot}"` +
        (PORT_OFFSET === 0
          ? ""
          : ` --allow-origin http://localhost:${VITE_PORT}` +
            ` --allow-origin http://127.0.0.1:${VITE_PORT}`),
      cwd: "..",
      // Corpus-scope stats: 200 only once the seeding ingest has landed, so
      // readiness means POPULATED, never merely bound.
      url: `http://127.0.0.1:${DEVSERVER_PORT}/graph_stats`,
      env: {
        ...embeddingsDeclarationEnv,
        // The offset moved the fixture, so the declaration the devserver
        // resolves has to move with it or it dials a port nothing answers.
        HYLLA_PROVIDERS__FIXTURE__BASE_URL: `http://${EMBEDDINGS_HOST}:${EMBEDDINGS_PORT}${embeddingsBaseUrl.pathname.replace(/\/$/, "")}`,
        HYLLA_FE_API_ADDR: DEVSERVER_ADDR,
        HYLLA_DATA_DIR: dataDirPath,
      },
      // The pinned binary is already built; this covers the seeding ingest.
      timeout: 900_000,
      reuseExistingServer,
    },
    {
      // `pnpm dev` (`vite`) run through node directly, with TurboFan's fast
      // API calls off: under long e2e load V8 aborts in Buffer.byteLength on
      // that path ("Lazy deopt after a fast API call"), killing the server
      // mid-run. Card e2e-devserver-dies-under-load-2026-10-25. NODE_OPTIONS
      // refuses this V8 flag, hence the explicit node. Remove when V8 is fixed.
      // The supervisor makes any other death loud and named.
      command: builtPage
        ? builtPageCommand
        : `${JSON.stringify(process.execPath)} tests/page-server.mjs ${JSON.stringify(process.execPath)} --no-turbo-fast-api-calls node_modules/vite/bin/vite.js --port ${VITE_PORT} --strictPort`,
      name: "page-server",
      stdout: "pipe",
      url: `http://localhost:${VITE_PORT}`,
      // The browser's backend URL is baked at dev-server start, so it is
      // declared HERE rather than left to the compiled default — otherwise an
      // offset run serves a frontend pointing at the pinned devserver.
      env: {
        HYLLA_VITE_PORT: String(VITE_PORT),
        VITE_HYLLA_FE_API_URL: `http://${DEVSERVER_ADDR}`,
        ...(builtPage ? { HYLLA_E2E_BUILT_PAGE: "1" } : {}),
      },
      reuseExistingServer,
      // The built page pays its production build first.
      timeout: builtPage ? 600_000 : 30_000,
    },
  ],
  projects: [
    ...CHROMIUM_VIEWPORTS.map(({ name, width, height }) => ({
      name,
      testIgnore: QUIET_BOARD_SPECS,
      ...(builtPage ? { testMatch: BUILT_PAGE_SPECS } : {}),
      use: {
        ...devices["Desktop Chrome"],
        viewport: { width, height },
      },
    })),
    // WebKit, the engine the desktop app and the phone render with, for the
    // specs whose subject is scrolling, layout and typing, where the engines
    // differ, and for the console-collector controls that range WebKit's own
    // reports.
    ...[
      [375, 667],
      [768, 1024],
      [1280, 800],
    ].map(([width, height]) => ({
      name: `webkit-${width}x${height}`,
      testMatch: builtPage
        ? BUILT_PAGE_SPECS
        : /(board-edit-stale-base|board-respond-stale|board-answer-reconcile|board-answer-header|board-picker-many|board-window|board-nesting|board-link-view|board-load-retry|board-finder-narrow|board-search-dock|board-settings-request|board-columns-focus|board-way-back|resize-loop|board-card-actions|board-card-load-error|board-fold-keys|board-card-in-place|board-send-once|board-drafts|board-draft-refused|board-card-markdown|board-new-attachment|board-sort-filter|board-typed-line|board-second-question|board-long-thread|console-errors|graph-code-flow|listen-refused|board-long-question|phone-compose|phone-files|phone-keyboard-bar|phone-keyboard-typing|phone-link-picker|phone-nav|phone-select-copy|phone-board-hold|phone-status-strip|phone-terminal-cover|phone-terminal-drag|phone-terminal-edit|phone-terminal-keys|phone-terminal-select|phone-terminal-typing|phone-to-list-close|protocol-capture|settings-search|status-bar-path|tauri-ipc-mock|terminal-cover-focus|zoom)\.spec\.ts$/,
      use: {
        ...devices["Desktop Safari"],
        viewport: { width, height },
      },
    })),
  ],
});
