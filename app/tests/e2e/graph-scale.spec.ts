import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import {
  type FileHandle,
  open,
  readFile,
  realpath,
  stat,
  writeFile,
} from "node:fs/promises";
import { arch, cpus, platform, release } from "node:os";
import { isAbsolute, resolve } from "node:path";
import { graphLayoutFor } from "../../src/features/graph/graphLayout";
import { collectConsoleErrors, collectPageErrors } from "./console-collectors";
import { skipUnlessDogfoodCorpus } from "./corpus-scope";
import { pickCandidateNode } from "./hover-sweep";
import {
  type APIRequestContext,
  expect,
  type Locator,
  type Page,
  type TestInfo,
  test,
} from "./protocol-capture";

/**
 * FE3b — exact declaration-view Cosmos scale lock against the LIVE devserver.
 *
 * The measurement target is immutable: `hylla@main`, exactly 65,275 returned,
 * rendered, and runtime Cosmos points. Each of three repeated paired tests
 * measures wheel and drag on two genuinely cold pages, producing six samples.
 * No warmup, settle delay, averaging, retry-to-green, reduced corpus, software
 * renderer, or environment budget override is accepted.
 */

const BACKEND = process.env.HYLLA_FE_API_ADDR ?? "127.0.0.1:4952";
const ARTIFACT_ID = "hylla";
const BRANCH = "main";
const EXPECTED_RAW_NODE_COUNT = 179_128;
const EXACT_NODE_COUNT = 65_275;
const FIXTURE_ID = "fe3b-e4c0-schema30-v1";
const FIXTURE_MANIFEST_PATH = "docs/fixtures/FE3B_E4C0_FIXTURE.json";
const DEFAULT_FIXTURE_PATH = ".hylla/dogfood-fe3b-e4c0.db";
const EXPECTED_DB_BYTE_SIZE = 283_066_368;
const EXPECTED_DB_SHA256 =
  "c452637f571235357050cb167d71722f5a82fd0e9a0de1ffcbff55c1bb2be4c0";
const EXPECTED_SQLITE_SCHEMA_VERSION = 30;
const EXPECTED_COSMOS_VERSION = "3.3.0";
const EXPECTED_COSMOS_DIST_SHA256 =
  "a8c437f67129e758b6fd025a5c64ec9702e7594f977e5d34ada3ac8c4b67cbaf";
const GRAPH_URL = `/graph.html?artifact_id=${ARTIFACT_ID}&branch=${BRANCH}`;
const LOAD_BUDGET_MS = 120_000;
const CAM_BUDGET_MS = 2000;
const FOLD_BUDGET_MS = 10_000;
const FINDING_PREFIX = "FINDING+STOP FE3b camera budget missed";

test.use({ trace: "on" });
test.describe.configure({
  mode: "serial",
  retries: 0,
  timeout: LOAD_BUDGET_MS * 2 + 60_000,
});

interface GraphHead {
  node_count: number;
  edge_count: number;
  max_snapshot: number;
}

interface CameraState {
  x: number;
  y: number;
  k: number;
}

interface CameraProbe {
  action: string;
  armedAt: number;
  startedAt: number | null;
  firstMoveAt: number | null;
  firstPaintAt: number | null;
  completedAt: number | null;
  durationMs: number | null;
  userDriven: boolean;
}

interface CosmosSeam {
  readonly ready: boolean;
  readonly nodeCount: number;
  readonly hoveredNodeId: string | null;
  hasChildren(id: string): boolean;
  getCamera(): CameraState;
  armCameraProbe(action: string): void;
  readCameraProbe(): CameraProbe | null;
}

type CosmosWindow = Window & { __hyllaCosmos?: CosmosSeam };

interface RendererInfo {
  vendor: string;
  renderer: string;
  unmaskedVendor: string;
  unmaskedRenderer: string;
}

interface ExactScaleState {
  rawHead: GraphHead;
  nodes: number;
  rendered: number;
  hudRendered: number;
  runtimeNodeCount: number;
  renderer: RendererInfo;
  backend: BackendEvidence;
}

interface ScaleCapture {
  rawHead: GraphHead | null;
  counts: {
    summaryNodes: number | null;
    rendered: number | null;
    hudRendered: number | null;
    runtimeNodeCount: number | null;
  };
  renderer: RendererInfo | null;
  backend: BackendEvidence;
}

interface BackendEvidence {
  configuredValue: string;
  parsedUrl: string | null;
  expectedOrigin: string | null;
  hostname: string | null;
  port: number | null;
  loopback: boolean | null;
  requestProbeUrl: string | null;
  requestProbeOrigin: string | null;
  pageGraphViewResponseUrl: string | null;
  pageGraphViewResponseOrigin: string | null;
  viteHyllaFeApiUrl: string | null;
  viteHyllaFeApiOrigin: string | null;
  normalizationError: string | null;
}

interface BackendProcessEvidence {
  listenerQuery: string | null;
  listenerPids: number[];
  pid: number | null;
  command: string | null;
  cwd: string | null;
  dbArgument: string | null;
  canonicalDbArgument: string | null;
  canonicalConfiguredDb: string | null;
  matchesConfiguredDb: boolean;
  openDatabaseQuery: string | null;
  openDatabaseLsof: string | null;
  openDatabaseFiles: OpenDatabaseFileEvidence[];
  matchingDatabaseFile: OpenDatabaseFileEvidence | null;
  error: string | null;
}

interface OpenDatabaseFileEvidence {
  fd: string;
  access: string | null;
  rawDevice: string | null;
  device: string | null;
  inode: string | null;
  path: string | null;
  identityMatches: boolean;
}

interface SourceEvidence {
  worktree: string;
  headCommit: string | null;
  porcelainStatus: string | null;
  sourceClean: boolean | null;
  error: string | null;
}

interface SidecarEvidence {
  path: string;
  exists: boolean;
  byteSize: number;
  error: string | null;
}

interface DatabaseEvidence {
  requestedPath: string;
  configuredPath: string;
  absolutePath: string;
  canonicalPath: string | null;
  device: string | null;
  inode: string | null;
  mtimeNs: string | null;
  ctimeNs: string | null;
  afterHashDevice: string | null;
  afterHashInode: string | null;
  afterHashMtimeNs: string | null;
  afterHashCtimeNs: string | null;
  expectedAbsolutePath: string;
  byteSize: number | null;
  afterHashByteSize: number | null;
  expectedByteSize: number;
  sha256: string | null;
  expectedSha256: string;
  sidecarsBeforeHash: {
    wal: SidecarEvidence;
    journal: SidecarEvidence;
    shm: SidecarEvidence;
  };
  sidecarsAfterHash: {
    wal: SidecarEvidence;
    journal: SidecarEvidence;
    shm: SidecarEvidence;
  };
  logicalSidecarsEmpty: boolean;
  hashedHandleStable: boolean;
  matchesExpected: boolean;
  error: string | null;
}

interface FixtureManifestEvidence {
  relativePath: string;
  absolutePath: string;
  fixtureId: string | null;
  localIgnoredPath: string | null;
  byteSize: number | null;
  sha256: string | null;
  sqliteSchemaVersion: number | null;
  migrationSqliteSchemaVersion: number | null;
  expected: {
    fixtureId: string;
    localIgnoredPath: string;
    byteSize: number;
    sha256: string;
    sqliteSchemaVersion: number;
  };
  workingTreeSha256: string | null;
  headBlobSha256: string | null;
  contentMatchesHead: boolean;
  matchesExpected: boolean;
  error: string | null;
}

interface CosmosRuntimeEvidence {
  manifestPin: string | null;
  manifestReadError: string | null;
  packagePath: string;
  resolvedPackagePath: string | null;
  installedVersion: string | null;
  distPath: string;
  resolvedDistPath: string | null;
  distSha256: string | null;
  expectedVersion: string;
  expectedDistSha256: string;
  matchesExpected: boolean;
  error: string | null;
}

/**
 * Parses `nodes: N`, `rendered: R` and the renderer readiness word out of ONE
 * graph-data-summary string. Takes text rather than a locator so the caller
 * owns WHEN the page is observed: every gate term must come from a single
 * observation, and a locator read here would be a second one.
 * The word bound rejects a longer term merely starting with `ready`.
 */
function parseSummary(text: string): {
  nodes: number;
  rendered: number;
  rendererReady: boolean;
} {
  return {
    nodes: Number(/nodes:\s*(\d+)/.exec(text)?.[1] ?? "NaN"),
    rendered: Number(/rendered:\s*(\d+)/.exec(text)?.[1] ?? "NaN"),
    rendererReady: /renderer:\s*ready(?![\w-])/.test(text),
  };
}

/**
 * ONE settled-summary match, asserted atomically. Readiness is NON-MONOTONIC:
 * GraphPage clears it on every view rebuild and the ~2s head poll can rebuild at
 * any moment, so reading readiness out of a snapshot taken AFTER a separate
 * barrier asserts a TRANSIENT state and races the next cycle. The backreference
 * binds `rendered === nodes` and readiness to a SINGLE snapshot; Playwright's
 * web-first retry settles it, and a renderer that never flips still times out red.
 * The readiness term is last, so without a bound it matches any longer word that
 * merely starts with it: the lookahead rules that out, keeping a future state
 * spelled `readying` or `ready-stale` from reading as settled.
 */
const SETTLED_SUMMARY =
  /nodes:\s*([1-9]\d*)\s*·\s*edges:\s*\d+\s*·\s*rendered:\s*\1\s*·\s*renderer:\s*ready(?![\w-])/;

/** Every unavailable or failed measurement is a stop, never a skip/pass. */
function finding(reason: string): Error {
  return new Error(`${FINDING_PREFIX}: ${reason}`);
}

/** URL normalization used identically for the configured and observed origins. */
function parseBackendUrl(): URL {
  const url = new URL(BACKEND.includes("://") ? BACKEND : `http://${BACKEND}`);
  if (
    url.protocol !== "http:" ||
    url.username !== "" ||
    url.password !== "" ||
    url.pathname !== "/" ||
    url.search !== "" ||
    url.hash !== ""
  ) {
    throw new Error(`unsupported backend URL ${url.href}`);
  }
  if (url.port === "") {
    throw new Error(`backend URL requires an explicit TCP port: ${url.href}`);
  }
  return url;
}

/** Only an explicit local listener is valid for the canonical machine run. */
function isLoopbackHostname(hostname: string): boolean {
  return (
    hostname.toLowerCase() === "localhost" ||
    hostname === "127.0.0.1" ||
    hostname === "::1"
  );
}

/** Captures backend bindings before any precondition can stop the sample. */
function initialBackendEvidence(): BackendEvidence {
  const viteHyllaFeApiUrl = process.env.VITE_HYLLA_FE_API_URL ?? null;
  try {
    const backendUrl = parseBackendUrl();
    const viteUrl =
      viteHyllaFeApiUrl === null ? null : new URL(viteHyllaFeApiUrl);
    return {
      configuredValue: BACKEND,
      parsedUrl: backendUrl.href,
      expectedOrigin: backendUrl.origin,
      hostname: backendUrl.hostname,
      port: Number(backendUrl.port),
      loopback: isLoopbackHostname(backendUrl.hostname),
      requestProbeUrl: null,
      requestProbeOrigin: null,
      pageGraphViewResponseUrl: null,
      pageGraphViewResponseOrigin: null,
      viteHyllaFeApiUrl,
      viteHyllaFeApiOrigin: viteUrl?.origin ?? null,
      normalizationError: null,
    };
  } catch (error) {
    return {
      configuredValue: BACKEND,
      parsedUrl: null,
      expectedOrigin: null,
      hostname: null,
      port: null,
      loopback: null,
      requestProbeUrl: null,
      requestProbeOrigin: null,
      pageGraphViewResponseUrl: null,
      pageGraphViewResponseOrigin: null,
      viteHyllaFeApiUrl,
      viteHyllaFeApiOrigin: null,
      normalizationError:
        error instanceof Error ? error.message : String(error),
    };
  }
}

/** Reads one SQLite sidecar without converting an unexpected I/O error to absence. */
async function readSidecar(path: string): Promise<SidecarEvidence> {
  try {
    return {
      path,
      exists: true,
      byteSize: (await stat(path)).size,
      error: null,
    };
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") {
      return { path, exists: false, byteSize: 0, error: null };
    }
    return {
      path,
      exists: false,
      byteSize: 0,
      error: error instanceof Error ? error.message : String(error),
    };
  }
}

/** Captures logical WAL/journal bytes and metadata-only SHM bytes around hashing. */
async function databaseSidecars(absolutePath: string): Promise<{
  wal: SidecarEvidence;
  journal: SidecarEvidence;
  shm: SidecarEvidence;
}> {
  const [wal, journal, shm] = await Promise.all([
    readSidecar(`${absolutePath}-wal`),
    readSidecar(`${absolutePath}-journal`),
    readSidecar(`${absolutePath}-shm`),
  ]);
  return { wal, journal, shm };
}

/** Fail-loud wire validation for the raw full-artifact growth marker. */
function parseGraphHead(value: unknown): GraphHead {
  if (
    typeof value !== "object" ||
    value === null ||
    typeof (value as Record<string, unknown>).node_count !== "number" ||
    typeof (value as Record<string, unknown>).edge_count !== "number" ||
    typeof (value as Record<string, unknown>).max_snapshot !== "number"
  ) {
    throw finding(`invalid graph_head payload: ${JSON.stringify(value)}`);
  }
  return value as GraphHead;
}

/** SHA-256 of a non-database file path. */
async function sha256Path(path: string): Promise<string> {
  return await new Promise((resolveHash, rejectHash) => {
    const hash = createHash("sha256");
    const stream = createReadStream(path);
    stream.on("error", rejectHash);
    stream.on("data", (chunk) => hash.update(chunk));
    stream.on("end", () => resolveHash(hash.digest("hex")));
  });
}

/** SHA-256 through the already-open DB handle; never reopens its pathname. */
async function sha256Handle(handle: FileHandle): Promise<string> {
  return await new Promise((resolveHash, rejectHash) => {
    const hash = createHash("sha256");
    const stream = handle.createReadStream({ autoClose: false, start: 0 });
    stream.on("error", rejectHash);
    stream.on("data", (chunk) => hash.update(chunk));
    stream.on("end", () => resolveHash(hash.digest("hex")));
  });
}

/** Resolves the documented dogfood DB relative to the worktree, never `app/`. */
function databasePath(): string {
  const appRoot = process.cwd().endsWith("/app")
    ? process.cwd()
    : resolve(process.cwd(), "app");
  const worktree = resolve(appRoot, "..");
  const configured = process.env.HYLLA_STORAGE__DB_PATH ?? DEFAULT_FIXTURE_PATH;
  return isAbsolute(configured) ? configured : resolve(worktree, configured);
}

/** Canonical app/worktree roots for source and launch attribution. */
function workspacePaths(): { appRoot: string; worktree: string } {
  const appRoot = process.cwd().endsWith("/app")
    ? process.cwd()
    : resolve(process.cwd(), "app");
  return { appRoot, worktree: resolve(appRoot, "..") };
}

/** Read-only provenance over every tracked and untracked nonignored source byte. */
function sourceEvidence(): SourceEvidence {
  const { worktree } = workspacePaths();
  try {
    const headCommit = execFileSync("git", ["rev-parse", "HEAD"], {
      cwd: worktree,
      encoding: "utf8",
    }).trim();
    const porcelainStatus = execFileSync(
      "git",
      ["status", "--porcelain=v1", "--untracked-files=all"],
      { cwd: worktree, encoding: "utf8" },
    ).trim();
    return {
      worktree,
      headCommit,
      porcelainStatus,
      sourceClean: porcelainStatus === "",
      error: null,
    };
  } catch (error) {
    return {
      worktree,
      headCommit: null,
      porcelainStatus: null,
      sourceClean: null,
      error: error instanceof Error ? error.message : String(error),
    };
  }
}

/** Exact database bytes used to establish the ruled fixture identity. */
async function databaseEvidence(): Promise<DatabaseEvidence> {
  const { worktree } = workspacePaths();
  const requestedPath =
    process.env.HYLLA_STORAGE__DB_PATH ?? DEFAULT_FIXTURE_PATH;
  const absolutePath = databasePath();
  const expectedAbsolutePath = resolve(worktree, DEFAULT_FIXTURE_PATH);
  let canonicalPath: string | null = null;
  let device: string | null = null;
  let inode: string | null = null;
  let mtimeNs: string | null = null;
  let ctimeNs: string | null = null;
  let afterHashDevice: string | null = null;
  let afterHashInode: string | null = null;
  let afterHashMtimeNs: string | null = null;
  let afterHashCtimeNs: string | null = null;
  let byteSize: number | null = null;
  let afterHashByteSize: number | null = null;
  let dbHash: string | null = null;
  let sidecarsBeforeHash = await databaseSidecars(absolutePath);
  let sidecarsAfterHash = sidecarsBeforeHash;
  try {
    canonicalPath = await realpath(absolutePath);
    sidecarsBeforeHash = await databaseSidecars(absolutePath);
    let handle: FileHandle | null = null;
    try {
      handle = await open(canonicalPath, "r");
      const before = await handle.stat({ bigint: true });
      device = before.dev.toString();
      inode = before.ino.toString();
      mtimeNs = before.mtimeNs.toString();
      ctimeNs = before.ctimeNs.toString();
      byteSize = Number(before.size);
      dbHash = await sha256Handle(handle);
      const after = await handle.stat({ bigint: true });
      afterHashDevice = after.dev.toString();
      afterHashInode = after.ino.toString();
      afterHashMtimeNs = after.mtimeNs.toString();
      afterHashCtimeNs = after.ctimeNs.toString();
      afterHashByteSize = Number(after.size);
    } finally {
      await handle?.close();
    }
    sidecarsAfterHash = await databaseSidecars(absolutePath);
    const sidecarErrors = [
      ...Object.values(sidecarsBeforeHash),
      ...Object.values(sidecarsAfterHash),
    ].filter((sidecar) => sidecar.error !== null);
    const hashedHandleStable =
      device !== null &&
      device === afterHashDevice &&
      inode !== null &&
      inode === afterHashInode &&
      mtimeNs !== null &&
      mtimeNs === afterHashMtimeNs &&
      ctimeNs !== null &&
      ctimeNs === afterHashCtimeNs &&
      byteSize !== null &&
      byteSize === afterHashByteSize;
    const logicalSidecarsEmpty =
      sidecarErrors.length === 0 &&
      sidecarsBeforeHash.wal.byteSize === 0 &&
      sidecarsBeforeHash.journal.byteSize === 0 &&
      sidecarsAfterHash.wal.byteSize === 0 &&
      sidecarsAfterHash.journal.byteSize === 0;
    return {
      requestedPath,
      configuredPath: requestedPath,
      absolutePath,
      canonicalPath,
      device,
      inode,
      mtimeNs,
      ctimeNs,
      afterHashDevice,
      afterHashInode,
      afterHashMtimeNs,
      afterHashCtimeNs,
      expectedAbsolutePath,
      byteSize,
      afterHashByteSize,
      expectedByteSize: EXPECTED_DB_BYTE_SIZE,
      sha256: dbHash,
      expectedSha256: EXPECTED_DB_SHA256,
      sidecarsBeforeHash,
      sidecarsAfterHash,
      logicalSidecarsEmpty,
      hashedHandleStable,
      matchesExpected:
        byteSize === EXPECTED_DB_BYTE_SIZE &&
        dbHash === EXPECTED_DB_SHA256 &&
        logicalSidecarsEmpty &&
        hashedHandleStable,
      error:
        sidecarErrors.length === 0
          ? null
          : sidecarErrors
              .map((sidecar) => `${sidecar.path}: ${sidecar.error}`)
              .join(" | "),
    };
  } catch (error) {
    sidecarsAfterHash = await databaseSidecars(absolutePath);
    return {
      requestedPath,
      configuredPath: requestedPath,
      absolutePath,
      canonicalPath,
      device,
      inode,
      mtimeNs,
      ctimeNs,
      afterHashDevice,
      afterHashInode,
      afterHashMtimeNs,
      afterHashCtimeNs,
      expectedAbsolutePath,
      byteSize,
      afterHashByteSize,
      expectedByteSize: EXPECTED_DB_BYTE_SIZE,
      sha256: dbHash,
      expectedSha256: EXPECTED_DB_SHA256,
      sidecarsBeforeHash,
      sidecarsAfterHash,
      logicalSidecarsEmpty: false,
      hashedHandleStable: false,
      matchesExpected: false,
      error: error instanceof Error ? error.message : String(error),
    };
  }
}

/** Binds the ruled fixture identity to the exact manifest bytes committed at HEAD. */
async function fixtureManifestEvidence(): Promise<FixtureManifestEvidence> {
  const { worktree } = workspacePaths();
  const absolutePath = resolve(worktree, FIXTURE_MANIFEST_PATH);
  const expected = {
    fixtureId: FIXTURE_ID,
    localIgnoredPath: DEFAULT_FIXTURE_PATH,
    byteSize: EXPECTED_DB_BYTE_SIZE,
    sha256: EXPECTED_DB_SHA256,
    sqliteSchemaVersion: EXPECTED_SQLITE_SCHEMA_VERSION,
  };
  const evidence: FixtureManifestEvidence = {
    relativePath: FIXTURE_MANIFEST_PATH,
    absolutePath,
    fixtureId: null,
    localIgnoredPath: null,
    byteSize: null,
    sha256: null,
    sqliteSchemaVersion: null,
    migrationSqliteSchemaVersion: null,
    expected,
    workingTreeSha256: null,
    headBlobSha256: null,
    contentMatchesHead: false,
    matchesExpected: false,
    error: null,
  };
  try {
    const workingBytes = await readFile(absolutePath);
    const headBytes = execFileSync(
      "git",
      ["show", `HEAD:${FIXTURE_MANIFEST_PATH}`],
      { cwd: worktree },
    );
    evidence.workingTreeSha256 = createHash("sha256")
      .update(workingBytes)
      .digest("hex");
    evidence.headBlobSha256 = createHash("sha256")
      .update(headBytes)
      .digest("hex");
    evidence.contentMatchesHead = workingBytes.equals(headBytes);

    const manifest = JSON.parse(workingBytes.toString("utf8")) as {
      fixture_id?: unknown;
      local_ignored_path?: unknown;
      migration?: {
        expected_sqlite_schema_version?: unknown;
      };
      canonical_fixture?: {
        byte_size?: unknown;
        sha256?: unknown;
        sqlite_schema_version?: unknown;
      };
    };
    evidence.fixtureId =
      typeof manifest.fixture_id === "string" ? manifest.fixture_id : null;
    evidence.localIgnoredPath =
      typeof manifest.local_ignored_path === "string"
        ? manifest.local_ignored_path
        : null;
    evidence.byteSize =
      typeof manifest.canonical_fixture?.byte_size === "number"
        ? manifest.canonical_fixture.byte_size
        : null;
    evidence.sha256 =
      typeof manifest.canonical_fixture?.sha256 === "string"
        ? manifest.canonical_fixture.sha256
        : null;
    evidence.sqliteSchemaVersion =
      typeof manifest.canonical_fixture?.sqlite_schema_version === "number"
        ? manifest.canonical_fixture.sqlite_schema_version
        : null;
    evidence.migrationSqliteSchemaVersion =
      typeof manifest.migration?.expected_sqlite_schema_version === "number"
        ? manifest.migration.expected_sqlite_schema_version
        : null;
    evidence.matchesExpected =
      evidence.contentMatchesHead &&
      evidence.fixtureId === expected.fixtureId &&
      evidence.localIgnoredPath === expected.localIgnoredPath &&
      evidence.byteSize === expected.byteSize &&
      evidence.sha256 === expected.sha256 &&
      evidence.sqliteSchemaVersion === expected.sqliteSchemaVersion &&
      evidence.migrationSqliteSchemaVersion === expected.sqliteSchemaVersion;
    if (!evidence.matchesExpected) {
      throw new Error(
        `manifest mismatch: fixture=${evidence.fixtureId}, ` +
          `path=${evidence.localIgnoredPath}, size=${evidence.byteSize}, ` +
          `sha256=${evidence.sha256}, schema=${evidence.sqliteSchemaVersion}, ` +
          `migrationSchema=${evidence.migrationSqliteSchemaVersion}, ` +
          `contentMatchesHead=${evidence.contentMatchesHead}`,
      );
    }
  } catch (error) {
    evidence.error = error instanceof Error ? error.message : String(error);
  }
  return evidence;
}

/** Extracts the simple path-valued `--db` argument used by the devserver. */
function extractDbArgument(command: string): string | null {
  const match = /(?:^|\s)--db(?:=|\s+)(?:"([^"]+)"|'([^']+)'|([^\s]+))/.exec(
    command,
  );
  return match?.[1] ?? match?.[2] ?? match?.[3] ?? null;
}

/** Parses lsof field output into exact open-file records. */
function parseOpenDatabaseFiles(
  output: string,
  database: DatabaseEvidence,
): OpenDatabaseFileEvidence[] {
  const files: OpenDatabaseFileEvidence[] = [];
  let current: Omit<OpenDatabaseFileEvidence, "identityMatches"> | null = null;
  const finish = (): void => {
    if (current === null) return;
    const device =
      current.rawDevice === null ? null : BigInt(current.rawDevice).toString();
    files.push({
      ...current,
      device,
      identityMatches:
        current.path === database.canonicalPath &&
        device === database.device &&
        current.inode === database.inode,
    });
  };
  for (const line of output.split("\n")) {
    const field = line[0];
    const value = line.slice(1);
    if (field === "f") {
      finish();
      current = {
        fd: value,
        access: null,
        rawDevice: null,
        device: null,
        inode: null,
        path: null,
      };
    } else if (current !== null && field === "a") {
      current.access = value.trim() || null;
    } else if (current !== null && field === "D") {
      current.rawDevice = value;
    } else if (current !== null && field === "i") {
      current.inode = value;
    } else if (current !== null && field === "n") {
      current.path = value;
    }
  }
  finish();
  return files;
}

/**
 * Proves the one macOS TCP listener reached by BACKEND owns the configured DB.
 *
 * `lsof` supplies listener PID + cwd; `ps` supplies launch argv. Any ambiguity,
 * unsupported host/platform, missing flag, or path mismatch remains a finding.
 */
async function backendProcessEvidence(
  backend: BackendEvidence,
  database: DatabaseEvidence,
): Promise<BackendProcessEvidence> {
  const evidence: BackendProcessEvidence = {
    listenerQuery: null,
    listenerPids: [],
    pid: null,
    command: null,
    cwd: null,
    dbArgument: null,
    canonicalDbArgument: null,
    canonicalConfiguredDb: database.canonicalPath,
    matchesConfiguredDb: false,
    openDatabaseQuery: null,
    openDatabaseLsof: null,
    openDatabaseFiles: [],
    matchingDatabaseFile: null,
    error: null,
  };
  try {
    if (platform() !== "darwin") {
      throw new Error(
        `listener provenance supports macOS only, got ${platform()}`,
      );
    }
    if (
      backend.normalizationError !== null ||
      backend.port === null ||
      backend.loopback !== true
    ) {
      throw new Error(
        `backend must be an explicit loopback URL: ${
          backend.normalizationError ?? backend.configuredValue
        }`,
      );
    }
    if (process.env.HYLLA_STORAGE__DB_PATH === undefined) {
      throw new Error("HYLLA_STORAGE__DB_PATH must be explicit");
    }
    if (database.canonicalPath === null) {
      throw new Error("configured DB canonical path unavailable");
    }
    if (database.device === null || database.inode === null) {
      throw new Error("configured DB device/inode identity unavailable");
    }

    const listenerArgs = [
      "-nP",
      "-a",
      `-iTCP:${backend.port}`,
      "-sTCP:LISTEN",
      "-Fpctn",
    ];
    evidence.listenerQuery = `lsof ${listenerArgs.join(" ")}`;
    const listenerOutput = execFileSync("lsof", listenerArgs, {
      encoding: "utf8",
    });
    evidence.listenerPids = [
      ...new Set(
        listenerOutput
          .split("\n")
          .filter((line) => line.startsWith("p"))
          .map((line) => Number(line.slice(1)))
          .filter(Number.isSafeInteger),
      ),
    ];
    if (evidence.listenerPids.length !== 1) {
      throw new Error(
        `required exactly one LISTEN PID, observed ${evidence.listenerPids.join(",") || "none"}`,
      );
    }
    evidence.pid = evidence.listenerPids[0];
    evidence.command = execFileSync(
      "ps",
      ["-ww", "-p", String(evidence.pid), "-o", "command="],
      { encoding: "utf8" },
    ).trim();
    if (evidence.command === "") throw new Error("listener process args empty");

    const cwdOutput = execFileSync(
      "lsof",
      ["-nP", "-a", "-p", String(evidence.pid), "-d", "cwd", "-Fn"],
      { encoding: "utf8" },
    );
    evidence.cwd =
      cwdOutput
        .split("\n")
        .find((line) => line.startsWith("n"))
        ?.slice(1) ?? null;
    if (evidence.cwd === null || evidence.cwd === "") {
      throw new Error("listener cwd unavailable");
    }

    evidence.dbArgument = extractDbArgument(evidence.command);
    if (evidence.dbArgument === null) {
      throw new Error("listener process has no parseable --db argument");
    }
    const dbArgumentPath = isAbsolute(evidence.dbArgument)
      ? evidence.dbArgument
      : resolve(evidence.cwd, evidence.dbArgument);
    evidence.canonicalDbArgument = await realpath(dbArgumentPath);
    evidence.matchesConfiguredDb =
      evidence.canonicalDbArgument === database.canonicalPath;
    if (!evidence.matchesConfiguredDb) {
      throw new Error(
        `listener DB=${evidence.canonicalDbArgument}, configured=${database.canonicalPath}`,
      );
    }

    const openDatabaseArgs = [
      "-nP",
      "-a",
      "-p",
      String(evidence.pid),
      "-FpfDina",
      "--",
      database.canonicalPath,
    ];
    evidence.openDatabaseQuery = `lsof ${openDatabaseArgs.join(" ")}`;
    evidence.openDatabaseLsof = execFileSync("lsof", openDatabaseArgs, {
      encoding: "utf8",
    });
    evidence.openDatabaseFiles = parseOpenDatabaseFiles(
      evidence.openDatabaseLsof,
      database,
    );
    const identityMatches = evidence.openDatabaseFiles.filter(
      (file) => file.identityMatches,
    );
    if (identityMatches.length !== 1) {
      throw new Error(
        `required exactly one open main DB device/inode match, observed ${identityMatches.length}`,
      );
    }
    evidence.matchingDatabaseFile = identityMatches[0];
  } catch (error) {
    evidence.error = error instanceof Error ? error.message : String(error);
  }
  return evidence;
}

/** Pins both manifest intent and the resolved Cosmos runtime bytes Vite consumes. */
async function cosmosRuntimeEvidence(): Promise<CosmosRuntimeEvidence> {
  const { appRoot } = workspacePaths();
  const packagePath = resolve(
    appRoot,
    "node_modules/@cosmos.gl/graph/package.json",
  );
  const distPath = resolve(
    appRoot,
    "node_modules/@cosmos.gl/graph/dist/index.js",
  );
  const evidence: CosmosRuntimeEvidence = {
    manifestPin: null,
    manifestReadError: null,
    packagePath,
    resolvedPackagePath: null,
    installedVersion: null,
    distPath,
    resolvedDistPath: null,
    distSha256: null,
    expectedVersion: EXPECTED_COSMOS_VERSION,
    expectedDistSha256: EXPECTED_COSMOS_DIST_SHA256,
    matchesExpected: false,
    error: null,
  };
  try {
    try {
      const manifest = JSON.parse(
        await readFile(resolve(appRoot, "package.json"), "utf8"),
      ) as { dependencies?: Record<string, string> };
      evidence.manifestPin =
        manifest.dependencies?.["@cosmos.gl/graph"] ?? null;
    } catch (error) {
      evidence.manifestReadError =
        error instanceof Error ? error.message : String(error);
    }
    evidence.resolvedPackagePath = await realpath(packagePath);
    evidence.resolvedDistPath = await realpath(distPath);
    const installedPackage = JSON.parse(
      await readFile(evidence.resolvedPackagePath, "utf8"),
    ) as { version?: unknown };
    evidence.installedVersion =
      typeof installedPackage.version === "string"
        ? installedPackage.version
        : null;
    evidence.distSha256 = await sha256Path(evidence.resolvedDistPath);
    evidence.matchesExpected =
      evidence.manifestPin === EXPECTED_COSMOS_VERSION &&
      evidence.installedVersion === EXPECTED_COSMOS_VERSION &&
      evidence.distSha256 === EXPECTED_COSMOS_DIST_SHA256;
    if (!evidence.matchesExpected) {
      throw new Error(
        `Cosmos mismatch: manifest=${evidence.manifestPin}, ` +
          `installed=${evidence.installedVersion}, distSha256=${evidence.distSha256}`,
      );
    }
  } catch (error) {
    evidence.error = error instanceof Error ? error.message : String(error);
  }
  return evidence;
}

/** One and only one canvas must expose a real WebGL2 hardware renderer. */
async function rendererInfo(page: Page): Promise<RendererInfo> {
  return await page.evaluate(() => {
    const canvases = [
      ...document.querySelectorAll<HTMLCanvasElement>(
        '[data-testid="graph-canvas-root"] canvas',
      ),
    ];
    if (canvases.length !== 1) {
      throw new Error(`expected one canvas, observed ${canvases.length}`);
    }
    const gl = canvases[0].getContext("webgl2");
    if (!gl) throw new Error("the sole graph canvas is not WebGL2");
    const debug = gl.getExtension("WEBGL_debug_renderer_info");
    if (!debug) throw new Error("WEBGL_debug_renderer_info unavailable");
    return {
      vendor: String(gl.getParameter(gl.VENDOR)),
      renderer: String(gl.getParameter(gl.RENDERER)),
      unmaskedVendor: String(gl.getParameter(debug.UNMASKED_VENDOR_WEBGL)),
      unmaskedRenderer: String(gl.getParameter(debug.UNMASKED_RENDERER_WEBGL)),
    };
  });
}

/**
 * Cold-loads the exact deep-linked view and rejects any count or renderer drift
 * before timing. The summary and runtime seam prove no silent render cap.
 */
async function loadExactScale(
  page: Page,
  request: APIRequestContext,
  capture?: ScaleCapture,
): Promise<ExactScaleState> {
  const backend = capture?.backend ?? initialBackendEvidence();
  if (capture) capture.backend = backend;
  if (backend.normalizationError !== null || backend.expectedOrigin === null) {
    throw finding(
      `backend origin normalization failed: ${backend.normalizationError}`,
    );
  }
  if (backend.loopback !== true) {
    throw finding(`BACKEND is not loopback: ${backend.configuredValue}`);
  }
  if (
    backend.viteHyllaFeApiOrigin !== null &&
    backend.viteHyllaFeApiOrigin !== backend.expectedOrigin
  ) {
    throw finding(
      `VITE_HYLLA_FE_API_URL origin=${backend.viteHyllaFeApiOrigin}, ` +
        `required=${backend.expectedOrigin}`,
    );
  }

  const query = `artifact_id=${ARTIFACT_ID}&branch=${BRANCH}`;
  const headResponse = await request.get(
    new URL(`/graph_head?${query}`, backend.expectedOrigin).href,
  );
  backend.requestProbeUrl = headResponse.url();
  backend.requestProbeOrigin = new URL(backend.requestProbeUrl).origin;
  if (backend.requestProbeOrigin !== backend.expectedOrigin) {
    throw finding(
      `request probe origin=${backend.requestProbeOrigin}, required=${backend.expectedOrigin}`,
    );
  }
  if (!headResponse.ok()) {
    throw finding(`graph_head HTTP ${headResponse.status()}`);
  }
  const rawHead = parseGraphHead(await headResponse.json());
  if (capture) capture.rawHead = rawHead;
  if (rawHead.node_count !== EXPECTED_RAW_NODE_COUNT) {
    throw finding(
      `raw graph_head node_count=${rawHead.node_count}, required=${EXPECTED_RAW_NODE_COUNT}`,
    );
  }

  const summary = page.getByTestId("graph-data-summary");
  try {
    const graphViewResponsePromise = page.waitForResponse(
      (response) => {
        try {
          return (
            response.request().method() === "POST" &&
            new URL(response.url()).pathname === "/graph_view"
          );
        } catch {
          return false;
        }
      },
      { timeout: LOAD_BUDGET_MS },
    );
    await page.goto(GRAPH_URL);
    const graphViewResponse = await graphViewResponsePromise;
    backend.pageGraphViewResponseUrl = graphViewResponse.url();
    backend.pageGraphViewResponseOrigin = new URL(
      backend.pageGraphViewResponseUrl,
    ).origin;
    if (backend.pageGraphViewResponseOrigin !== backend.expectedOrigin) {
      throw finding(
        `page graph_view origin=${backend.pageGraphViewResponseOrigin}, ` +
          `required=${backend.expectedOrigin}`,
      );
    }
    if (!graphViewResponse.ok()) {
      throw finding(`page graph_view HTTP ${graphViewResponse.status()}`);
    }
    await expect(summary).toBeVisible({ timeout: LOAD_BUDGET_MS });
    await page.waitForFunction(
      () => (window as unknown as CosmosWindow).__hyllaCosmos?.ready === true,
      undefined,
      { timeout: LOAD_BUDGET_MS },
    );
    // The seam flips in the same tick as the React state update, so the
    // waitForFunction above releases BEFORE the summary text re-renders. This
    // single match carries readiness AND `rendered === nodes` off ONE snapshot;
    // the exact-count gate below is a separate property over stable counts.
    await expect(summary).toContainText(SETTLED_SUMMARY, {
      timeout: LOAD_BUDGET_MS,
    });
  } catch (error) {
    throw finding(
      `live exact view unavailable: ${
        error instanceof Error ? error.message : String(error)
      }`,
    );
  }

  // ONE synchronous browser task, so the event loop cannot move the renderer
  // between the terms: DOM counts, seam count and both readiness signals all
  // witness the SAME page state. Separate reads are separate states.
  const observed = await page.evaluate(() => {
    const textOf = (testid: string) =>
      document.querySelector(`[data-testid="${testid}"]`)?.textContent ?? "";
    const seam = (window as unknown as CosmosWindow).__hyllaCosmos;
    return {
      summaryText: textOf("graph-data-summary"),
      hudText: textOf("graph-rendered-count"),
      ready: seam?.ready === true,
      nodeCount: seam?.nodeCount ?? -1,
    };
  });
  const summaryText = observed.summaryText;
  const runtimeNodeCount = observed.nodeCount;
  const { nodes, rendered, rendererReady } = parseSummary(summaryText);
  const hudRendered = parseCountLine(observed.hudText);
  if (capture) {
    capture.counts = {
      summaryNodes: nodes,
      rendered,
      hudRendered,
      runtimeNodeCount,
    };
  }
  // Readiness is a PRECONDITION of camera timing, and the counts reach their
  // exact value inside the rAF window before the renderer marks itself ready —
  // so the count terms alone cannot witness it. Both the rendered word and the
  // seam flag come from the counted observation, and readiness carries its own
  // cause so it never reads as a count drift.
  if (!rendererReady || !observed.ready) {
    throw finding(
      `renderer readiness gate unavailable: the counted observation reports ` +
        `renderer not ready: seam=${observed.ready}, summary=${summaryText.trim()}`,
    );
  }
  if (
    nodes !== EXACT_NODE_COUNT ||
    rendered !== EXACT_NODE_COUNT ||
    hudRendered !== EXACT_NODE_COUNT ||
    runtimeNodeCount !== EXACT_NODE_COUNT
  ) {
    throw finding(
      `exact-count gate unavailable: summary=${nodes}, rendered=${rendered}, ` +
        `hud=${hudRendered}, runtime=${runtimeNodeCount}, required=${EXACT_NODE_COUNT}`,
    );
  }
  let renderer: RendererInfo;
  try {
    renderer = await rendererInfo(page);
  } catch (error) {
    throw finding(
      `hardware WebGL2 measurement unavailable: ${
        error instanceof Error ? error.message : String(error)
      }`,
    );
  }
  const identity =
    `${renderer.vendor} ${renderer.renderer} ` +
    `${renderer.unmaskedVendor} ${renderer.unmaskedRenderer}`;
  if (capture) capture.renderer = renderer;
  if (
    /swiftshader|llvmpipe|softpipe|lavapipe|software|warp|microsoft basic render driver/i.test(
      identity,
    )
  ) {
    throw finding(`software renderer measurement unavailable: ${identity}`);
  }

  return {
    rawHead,
    nodes,
    rendered,
    hudRendered,
    runtimeNodeCount,
    renderer,
    backend,
  };
}

/** `label: N` as a number; NaN on a miss so a gate fails rather than passes. */
function parseCountLine(text: string): number {
  return Number(/:\s*(\d+)/.exec(text)?.[1] ?? "NaN");
}

/** Reads a `data-testid` count line as its own observation of the page. */
/**
 * The canvas fills the frame's canvas area to the viewport's right and bottom
 * edges: right of the docked column and under the search row in the wide
 * band, under the bar in the narrow and phone bands (`graphLayout.ts`).
 */
async function expectCanvasFillsItsArea(
  page: Page,
  root: Locator,
): Promise<void> {
  const viewport = page.viewportSize();
  expect(viewport).not.toBeNull();
  if (viewport === null) return;
  const band = graphLayoutFor(viewport.width, viewport.height).band;
  await expect(page.getByTestId("graph-frame")).toHaveAttribute(
    "data-graph-band",
    band,
  );
  const box = await root.boundingBox();
  const above = await page
    .getByTestId(band === "wide" ? "graph-search-row" : "graph-bar")
    .boundingBox();
  const dock =
    band === "wide" ? await page.getByTestId("graph-dock").boundingBox() : null;
  expect(box).not.toBeNull();
  expect(above).not.toBeNull();
  if (box === null || above === null) return;
  expect(box.x).toBeLessThanOrEqual(
    (dock === null ? 0 : dock.x + dock.width) + 1,
  );
  expect(box.y).toBeLessThanOrEqual(above.y + above.height + 1);
  expect(box.x + box.width).toBeGreaterThanOrEqual(viewport.width - 1);
  expect(box.y + box.height).toBeGreaterThanOrEqual(viewport.height - 1);
}

async function hudCount(page: Page, testid: string): Promise<number> {
  return parseCountLine((await page.getByTestId(testid).textContent()) ?? "");
}

/** Waits until a paint opportunity follows Cosmos's first user transform. */
async function readFirstPaint(
  page: Page,
  action: string,
): Promise<CameraProbe | null> {
  try {
    await page.waitForFunction(
      (expectedAction) => {
        const probe = (
          window as unknown as CosmosWindow
        ).__hyllaCosmos?.readCameraProbe();
        return (
          probe?.action === expectedAction &&
          probe.userDriven &&
          probe.startedAt !== null &&
          probe.firstMoveAt !== null &&
          probe.firstPaintAt !== null &&
          probe.durationMs !== null
        );
      },
      action,
      // Evidence collection may outlive the budget; pass/fail uses the raw
      // arm-to-post-transform-paint duration and remains strictly under budget.
      { timeout: 10_000 },
    );
  } catch {
    // Preserve the raw incomplete probe in the finding artifact.
  }
  return await page.evaluate(
    () =>
      (window as unknown as CosmosWindow).__hyllaCosmos?.readCameraProbe() ??
      null,
  );
}

/** Best-effort attachment that never replaces the original finding. */
async function attachEvidence(
  page: Page,
  testInfo: TestInfo,
  action: "wheel" | "drag",
  evidence: Record<string, unknown>,
): Promise<string[]> {
  const attachmentErrors: string[] = [];
  const screenshotPath = testInfo.outputPath(`fe3b-${action}.png`);
  try {
    await page.screenshot({ path: screenshotPath, fullPage: true });
    await testInfo.attach(`fe3b-${action}-screenshot`, {
      path: screenshotPath,
      contentType: "image/png",
    });
  } catch (error) {
    attachmentErrors.push(
      `screenshot: ${error instanceof Error ? error.message : String(error)}`,
    );
  }

  evidence.attachmentErrors = attachmentErrors;
  const outputPath = testInfo.outputPath(`fe3b-${action}-measurement.json`);
  try {
    await writeFile(outputPath, `${JSON.stringify(evidence, null, 2)}\n`);
    await testInfo.attach(`fe3b-${action}-measurement`, {
      path: outputPath,
      contentType: "application/json",
    });
  } catch (error) {
    attachmentErrors.push(
      `json: ${error instanceof Error ? error.message : String(error)}`,
    );
  }
  return attachmentErrors;
}

/** Builds evidence available even when a precondition stops before navigation. */
async function initialEvidence(
  page: Page,
  testInfo: TestInfo,
  action: "wheel" | "drag",
  consoleErrors: string[],
  pageErrors: string[],
): Promise<Record<string, unknown>> {
  let userAgent: string | null = null;
  try {
    userAgent = await page.evaluate(() => navigator.userAgent);
  } catch {
    // A page may already have stopped; remaining device evidence still records.
  }
  const source = sourceEvidence();
  const database = await databaseEvidence();
  const backend = initialBackendEvidence();
  const [backendProcess, cosmosRuntime, fixtureManifest] = await Promise.all([
    backendProcessEvidence(backend, database),
    cosmosRuntimeEvidence(),
    fixtureManifestEvidence(),
  ]);
  return {
    phase: "initializing",
    reason: null,
    action,
    source,
    database,
    launch: {
      backend: BACKEND,
      graphUrl: GRAPH_URL,
      cwd: process.cwd(),
      argv: process.argv,
      hyllaFeApiAddrEnv: process.env.HYLLA_FE_API_ADDR ?? null,
      viteHyllaFeApiUrlEnv: process.env.VITE_HYLLA_FE_API_URL ?? null,
      hyllaStorageDbPathEnv: process.env.HYLLA_STORAGE__DB_PATH ?? null,
      hyllaE2eReuseServerEnv: process.env.HYLLA_E2E_REUSE_SERVER ?? null,
      hyllaFe3bCanonicalRunEnv: process.env.HYLLA_FE3B_CANONICAL_RUN ?? null,
    },
    runner: {
      retryAttempt: testInfo.retry,
      repeatEachIndex: testInfo.repeatEachIndex,
      project: testInfo.project.name,
      configWorkers: testInfo.config.workers,
      configRetries: testInfo.project.retries,
      configRepeatEach: testInfo.project.repeatEach,
      baseURL: testInfo.project.use.baseURL,
      configuredViewport: testInfo.project.use.viewport,
      pageViewport: page.viewportSize(),
      headless: testInfo.project.use.headless,
      userAgent,
    },
    cosmosRuntime,
    fixtureManifest,
    backendProcess,
    databaseAfter: null,
    backendProcessAfter: null,
    scope: {
      artifactId: ARTIFACT_ID,
      branch: BRANCH,
      expectedRawNodeCount: EXPECTED_RAW_NODE_COUNT,
      expectedDeclarationCount: EXACT_NODE_COUNT,
    },
    scale: {
      rawHead: null,
      counts: {
        summaryNodes: null,
        rendered: null,
        hudRendered: null,
        runtimeNodeCount: null,
      },
      renderer: null,
      backend,
    },
    environment: {
      os: { platform: platform(), release: release(), arch: arch() },
      cpu: {
        model: cpus()[0]?.model ?? "unknown",
        logicalCount: cpus().length,
      },
      browser: {
        name: page.context().browser()?.browserType().name() ?? "unknown",
        version: page.context().browser()?.version() ?? "unknown",
        userAgent,
      },
      viewport: page.viewportSize(),
    },
    inputDelta: null,
    baselineCamera: null,
    finalCamera: null,
    probe: null,
    verdict: {
      budgetMs: CAM_BUDGET_MS,
      comparator: "<",
      durationPass: false,
      movementPass: false,
      pass: false,
    },
    consoleErrors,
    pageErrors,
  };
}

/** Executes one cold-page camera sample and emits evidence before verdict. */
async function measureCamera(
  page: Page,
  request: APIRequestContext,
  testInfo: TestInfo,
  action: "wheel" | "drag",
): Promise<void> {
  const consoleErrors = collectConsoleErrors(page);
  const pageErrors = collectPageErrors(page);

  const evidence = await initialEvidence(
    page,
    testInfo,
    action,
    consoleErrors,
    pageErrors,
  );
  const capture = (evidence.scale ?? {}) as ScaleCapture;
  let failure: unknown = null;
  try {
    evidence.phase = "runner-precondition";
    const runner = evidence.runner as {
      retryAttempt: number;
      repeatEachIndex: number;
      project: string;
      configWorkers: number | string;
      configRetries: number;
      configRepeatEach: number;
      baseURL: string | undefined;
      configuredViewport: { width: number; height: number } | null;
      pageViewport: { width: number; height: number } | null;
      headless: boolean;
      userAgent: string | null;
    };
    const launch = evidence.launch as {
      hyllaE2eReuseServerEnv: string | null;
      hyllaFe3bCanonicalRunEnv: string | null;
    };
    const runnerViolations = [
      launch.hyllaFe3bCanonicalRunEnv === "1"
        ? null
        : `HYLLA_FE3B_CANONICAL_RUN=${launch.hyllaFe3bCanonicalRunEnv}`,
      launch.hyllaE2eReuseServerEnv === "0"
        ? null
        : `HYLLA_E2E_REUSE_SERVER=${launch.hyllaE2eReuseServerEnv}`,
      runner.project === "desktop-1280x800"
        ? null
        : `project=${runner.project}`,
      runner.configWorkers === 1 ? null : `workers=${runner.configWorkers}`,
      runner.configRetries === 0 ? null : `retries=${runner.configRetries}`,
      runner.retryAttempt === 0 ? null : `retryAttempt=${runner.retryAttempt}`,
      runner.configRepeatEach === 3
        ? null
        : `repeatEach=${runner.configRepeatEach}`,
      runner.repeatEachIndex >= 0 && runner.repeatEachIndex <= 2
        ? null
        : `repeatEachIndex=${runner.repeatEachIndex}`,
      runner.baseURL === "http://localhost:1420"
        ? null
        : `baseURL=${runner.baseURL}`,
      runner.configuredViewport?.width === 1280 &&
      runner.configuredViewport.height === 800
        ? null
        : `configuredViewport=${JSON.stringify(runner.configuredViewport)}`,
      runner.pageViewport?.width === 1280 && runner.pageViewport.height === 800
        ? null
        : `pageViewport=${JSON.stringify(runner.pageViewport)}`,
      runner.headless === false ? null : `headless=${runner.headless}`,
      runner.userAgent !== null &&
      !runner.userAgent.toLowerCase().includes("headlesschrome")
        ? null
        : `userAgent=${runner.userAgent}`,
    ].filter((violation): violation is string => violation !== null);
    if (runnerViolations.length > 0) {
      throw finding(`non-canonical runner: ${runnerViolations.join(", ")}`);
    }

    evidence.phase = "source-precondition";
    const source = evidence.source as SourceEvidence;
    if (source.error !== null) {
      throw finding(`source provenance unavailable: ${source.error}`);
    }
    if (source.sourceClean !== true) {
      throw finding(
        `source is dirty at HEAD ${source.headCommit}: ${source.porcelainStatus}`,
      );
    }

    evidence.phase = "database-precondition";
    const fixtureManifest = evidence.fixtureManifest as FixtureManifestEvidence;
    if (!fixtureManifest.matchesExpected) {
      throw finding(
        `fixture manifest mismatch: ${fixtureManifest.error ?? "unknown"}`,
      );
    }

    const database = evidence.database as DatabaseEvidence;
    if (!database.matchesExpected) {
      throw finding(
        `fixture DB mismatch: requested=${database.requestedPath}, ` +
          `path=${database.absolutePath}, size=${database.byteSize}, ` +
          `sha256=${database.sha256}, logicalSidecarsEmpty=${database.logicalSidecarsEmpty}, ` +
          `hashedHandleStable=${database.hashedHandleStable}, ` +
          `mtimeNs=${database.mtimeNs}->${database.afterHashMtimeNs}, ` +
          `ctimeNs=${database.ctimeNs}->${database.afterHashCtimeNs}, ` +
          `error=${database.error ?? "none"}`,
      );
    }

    evidence.phase = "cosmos-runtime-precondition";
    const cosmosRuntime = evidence.cosmosRuntime as CosmosRuntimeEvidence;
    if (!cosmosRuntime.matchesExpected) {
      throw finding(
        `resolved Cosmos runtime mismatch: ${cosmosRuntime.error ?? "unknown"}`,
      );
    }

    evidence.phase = "backend-process-precondition";
    const backendProcess = evidence.backendProcess as BackendProcessEvidence;
    if (
      backendProcess.error !== null ||
      backendProcess.matchesConfiguredDb !== true
    ) {
      throw finding(
        `backend process provenance unavailable: ${
          backendProcess.error ?? "DB path mismatch"
        }`,
      );
    }

    evidence.phase = "live-scale-precondition";
    const scale = await loadExactScale(page, request, capture);
    evidence.environment = {
      ...(evidence.environment as Record<string, unknown>),
      webgl: scale.renderer,
    };

    const root = page.getByTestId("graph-canvas-root");
    const box = await root.boundingBox();
    if (!box) throw finding("graph canvas has no bounding box");
    const cx = box.x + box.width / 2;
    const cy = box.y + box.height / 2;
    await page.mouse.move(cx, cy);

    const baseline = await page.evaluate(() => {
      const seam = (window as unknown as CosmosWindow).__hyllaCosmos;
      if (!seam) throw new Error("Cosmos seam unavailable");
      return seam.getCamera();
    });
    evidence.baselineCamera = baseline;

    const inputDelta: Record<string, number> =
      action === "wheel"
        ? { deltaX: 0, deltaY: -500 }
        : { deltaX: -200, deltaY: -120, steps: 10 };
    evidence.inputDelta = inputDelta;
    evidence.phase = "camera-dispatch";
    await page.evaluate((name) => {
      const seam = (window as unknown as CosmosWindow).__hyllaCosmos;
      if (!seam) throw new Error("Cosmos seam unavailable");
      seam.armCameraProbe(name);
    }, action);

    if (action === "wheel") {
      await page.mouse.wheel(inputDelta.deltaX, inputDelta.deltaY);
    } else {
      await page.mouse.down();
      await page.mouse.move(cx + inputDelta.deltaX, cy + inputDelta.deltaY, {
        steps: inputDelta.steps,
      });
      await page.mouse.up();
    }

    evidence.phase = "camera-verdict";
    const probe = await readFirstPaint(page, action);
    evidence.probe = probe;
    const finalCamera = await page.evaluate(() => {
      const seam = (window as unknown as CosmosWindow).__hyllaCosmos;
      if (!seam) throw new Error("Cosmos seam unavailable");
      return seam.getCamera();
    });
    evidence.finalCamera = finalCamera;

    const durationPass =
      probe?.action === action &&
      probe.userDriven &&
      probe.startedAt !== null &&
      probe.firstMoveAt !== null &&
      probe.firstPaintAt !== null &&
      probe.durationMs !== null &&
      probe.durationMs < CAM_BUDGET_MS;
    const movementPass =
      action === "wheel"
        ? finalCamera.k !== baseline.k
        : finalCamera.x !== baseline.x || finalCamera.y !== baseline.y;
    evidence.verdict = {
      budgetMs: CAM_BUDGET_MS,
      comparator: "<",
      durationPass,
      movementPass,
      pass: durationPass && movementPass,
    };

    if (
      !probe ||
      probe.action !== action ||
      !probe.userDriven ||
      probe.startedAt === null ||
      probe.firstMoveAt === null ||
      probe.firstPaintAt === null ||
      probe.durationMs === null
    ) {
      throw finding(
        `${action} produced no visible frame after its first user-driven camera transform`,
      );
    }
    if (probe.durationMs >= CAM_BUDGET_MS) {
      throw finding(
        `${action} durationMs=${probe.durationMs} is not <${CAM_BUDGET_MS}`,
      );
    }
    if (!movementPass) {
      throw finding(
        action === "wheel"
          ? `wheel did not change camera k (${baseline.k} -> ${finalCamera.k})`
          : `drag did not change camera x/y (${baseline.x},${baseline.y} -> ` +
              `${finalCamera.x},${finalCamera.y})`,
      );
    }
    if (consoleErrors.length > 0 || pageErrors.length > 0) {
      throw finding(
        `${action} emitted browser errors: ${[
          ...consoleErrors,
          ...pageErrors,
        ].join(" | ")}`,
      );
    }
    const alertCount = await page
      .locator('[role="alert"], [data-tone="error"]')
      .count();
    if (alertCount !== 0) {
      throw finding(`${action} surfaced ${alertCount} error marker(s)`);
    }

    evidence.phase = "post-action-provenance";
    const databaseAfter = await databaseEvidence();
    evidence.databaseAfter = databaseAfter;
    const backendProcessAfter = await backendProcessEvidence(
      scale.backend,
      databaseAfter,
    );
    evidence.backendProcessAfter = backendProcessAfter;
    if (!databaseAfter.matchesExpected) {
      throw finding(
        `post-${action} fixture DB mismatch: size=${databaseAfter.byteSize}, ` +
          `sha256=${databaseAfter.sha256}, logicalSidecarsEmpty=${databaseAfter.logicalSidecarsEmpty}, ` +
          `hashedHandleStable=${databaseAfter.hashedHandleStable}, ` +
          `mtimeNs=${databaseAfter.mtimeNs}->${databaseAfter.afterHashMtimeNs}, ` +
          `ctimeNs=${databaseAfter.ctimeNs}->${databaseAfter.afterHashCtimeNs}, ` +
          `error=${databaseAfter.error ?? "none"}`,
      );
    }
    if (
      backendProcessAfter.error !== null ||
      backendProcessAfter.matchesConfiguredDb !== true ||
      backendProcessAfter.matchingDatabaseFile === null
    ) {
      throw finding(
        `post-${action} backend process provenance unavailable: ${
          backendProcessAfter.error ?? "open DB identity mismatch"
        }`,
      );
    }
    evidence.phase = "complete";
  } catch (error) {
    failure = error;
    evidence.reason = error instanceof Error ? error.message : String(error);
  }

  try {
    const attachmentErrors = await attachEvidence(
      page,
      testInfo,
      action,
      evidence,
    );
    if (failure === null && attachmentErrors.length > 0) {
      throw finding(
        `evidence attachment failed: ${attachmentErrors.join(" | ")}`,
      );
    }
  } catch (attachmentError) {
    if (failure === null) {
      throw finding(
        `evidence attachment failed: ${
          attachmentError instanceof Error
            ? attachmentError.message
            : String(attachmentError)
        }`,
      );
    }
  }
  if (failure !== null) throw failure;
}

test.describe("graph @ exact 65,275 declarations (live devserver)", () => {
  // Runs before the fixture-identity evidence below: without the corpus there is
  // no measurement to attribute, and the serial mode would report the remaining
  // tests as "did not run" behind a failure that is harness, not product.
  test.beforeEach(async ({ request }) => {
    await skipUnlessDogfoodCorpus(request);
  });

  test("loads every node + fills its area at each viewport, zero errors", async ({
    page,
    request,
  }, testInfo) => {
    const consoleErrors = collectConsoleErrors(page);
    const pageErrors = collectPageErrors(page);

    const scale = await loadExactScale(page, request);
    await expectCanvasFillsItsArea(page, page.getByTestId("graph-canvas-root"));
    expect(scale.rawHead.node_count).toBe(EXPECTED_RAW_NODE_COUNT);
    expect(scale.nodes).toBe(EXACT_NODE_COUNT);
    expect(scale.rendered).toBe(EXACT_NODE_COUNT);
    expect(scale.hudRendered).toBe(EXACT_NODE_COUNT);
    expect(scale.runtimeNodeCount).toBe(EXACT_NODE_COUNT);
    await page.screenshot({
      path: testInfo.outputPath(`fe3b-load-${testInfo.project.name}.png`),
      fullPage: true,
    });
    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
    expect(pageErrors, pageErrors.join("\n")).toHaveLength(0);
  });

  test("paired first camera transform: wheel + drag each paint strictly under 2s", async ({
    browser,
    page,
    request,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "camera measurement runs once per repeat",
    );
    await measureCamera(page, request, testInfo, "wheel");

    const baseURL = testInfo.project.use.baseURL;
    const viewport = testInfo.project.use.viewport;
    if (
      baseURL !== "http://localhost:1420" ||
      viewport?.width !== 1280 ||
      viewport.height !== 800
    ) {
      throw finding(
        `fresh drag context config unavailable: baseURL=${baseURL}, ` +
          `viewport=${JSON.stringify(viewport)}`,
      );
    }
    const dragContext = await browser.newContext({ baseURL, viewport });
    try {
      const dragPage = await dragContext.newPage();
      await measureCamera(dragPage, dragContext.request, testInfo, "drag");
    } finally {
      await dragContext.close();
    }
  });

  test("folds a real hasChildren node within budget", async ({
    page,
    request,
  }, testInfo) => {
    test.skip(
      testInfo.project.name !== "desktop-1280x800",
      "fold check runs once",
    );
    const consoleErrors = collectConsoleErrors(page);
    const pageErrors = collectPageErrors(page);

    await loadExactScale(page, request);
    const root = page.getByTestId("graph-canvas-root");
    const box = await root.boundingBox();
    if (!box) throw new Error("no canvas box");
    const foldable = await pickCandidateNode(page, "foldable");
    expect(
      foldable,
      "exact corpus must expose a foldable Cosmos-picked node",
    ).not.toBeNull();
    if (!foldable) return;

    expect(await hudCount(page, "graph-folded-count")).toBe(0);
    await page.mouse.dblclick(foldable.sx, foldable.sy);
    await expect
      .poll(async () => hudCount(page, "graph-folded-count"), {
        timeout: FOLD_BUDGET_MS,
      })
      .toBe(1);
    expect(await hudCount(page, "graph-hidden-count")).toBeGreaterThan(0);
    await expect(
      page.locator('[role="alert"], [data-tone="error"]'),
    ).toHaveCount(0);
    expect(consoleErrors, consoleErrors.join("\n")).toHaveLength(0);
    expect(pageErrors, pageErrors.join("\n")).toHaveLength(0);
  });
});
