import { type SpawnSyncReturns, spawn, spawnSync } from "node:child_process";
import path from "node:path";
import type { APIRequestContext } from "@playwright/test";
import { refuseDataDirInCheckout, refuseInCheckout } from "../checkout-own";
import { HYLLA_CLI, pinnedBinary } from "../e2e-bins";
import { takeServeFolder } from "../serve-folder";
import { BACKEND_URL } from "./backend";
import embeddingsDeclarationEnv from "./fixtures/embedding-declaration.json" with {
  type: "json",
};

/**
 * Board writes made by SOMEONE ELSE: the product's own `hylla serve`, over
 * stdio, against the work graph the harness devserver reads. This is how an
 * orchestrator changes the board while a person has a card open, so a spec
 * about that uses the same door rather than a route the app itself calls.
 */

/** The most of serve's output one session may return before it fails loud. */
const SERVE_OUTPUT_BYTES = 256 * 1024 * 1024;

/** The process that holds one serve session open until it has answered. */
const SERVE_SESSION = path.join(import.meta.dirname, "serve-session.ts");

/**
 * A session at least this long writes {@link slowSessionLine} to the
 * worker's stderr, which Playwright keeps in the trace and the report.
 */
export const SLOW_SESSION_MS = 1_000;

/** The times `serve-session.ts` writes on close, on its own clock, in ms. */
export interface SessionTimes {
  scriptMs: number;
  spawnMs: number;
  firstAnswerMs: number | null;
  closeMs: number;
}

const TIMES_PREFIX = "serve-session: times ";

/** The session's times line from its stderr, or `null` if none is readable. */
export function sessionTimes(stderr: string): SessionTimes | null {
  const line = stderr.split("\n").findLast((l) => l.startsWith(TIMES_PREFIX));
  if (line === undefined) return null;
  let times: Partial<Record<keyof SessionTimes, unknown>>;
  try {
    times = JSON.parse(line.slice(TIMES_PREFIX.length));
  } catch {
    return null;
  }
  const { scriptMs, spawnMs, firstAnswerMs, closeMs } = times;
  if (
    typeof scriptMs !== "number" ||
    typeof spawnMs !== "number" ||
    typeof closeMs !== "number" ||
    (firstAnswerMs !== null && typeof firstAnswerMs !== "number")
  )
    return null;
  return { scriptMs, spawnMs, firstAnswerMs, closeMs };
}

/**
 * One stderr line that says where a slow session's time went, or `null` for
 * a session under {@link SLOW_SESSION_MS}. `wallMs` is how long the worker
 * waited on the session; `calls` counts the requests after `initialize`.
 * The worker is blocked for all of it, so a page's routed requests wait too:
 * this line tells that wait from a slow board.
 */
export function slowSessionLine(
  wallMs: number,
  stderr: string,
  calls: number,
): string | null {
  if (wallMs < SLOW_SESSION_MS) return null;
  const ms = (n: number) => `${Math.round(n)} ms`;
  const blocked =
    "The Playwright worker was blocked the whole time, so the page's routed requests waited on this test helper; only the time for the calls is the board's.";
  const head = `work-writes: the hylla serve session took ${ms(wallMs)}`;
  const times = sessionTimes(stderr);
  if (times === null)
    return `${head}, and the session gave no times. ${blocked}\n`;
  // `performance.now()` counts from the child's own start, so the wall time
  // past its close is mostly the child process starting up.
  const beforeScript = wallMs - times.closeMs + times.scriptMs;
  const callWord = calls === 1 ? "call" : "calls";
  const parts =
    times.firstAnswerMs === null
      ? `${ms(times.closeMs - times.spawnMs)} from spawning serve to its close, with no answer`
      : `${ms(times.firstAnswerMs - times.spawnMs)} from spawning serve to its first answer, ${ms(times.closeMs - times.firstAnswerMs)} for the ${calls} ${callWord} after it`;
  return `${head}: ${ms(beforeScript)} before the session script ran, ${parts}. ${blocked}\n`;
}

/**
 * Runs `serve-session.ts` with `session`, whose lines hold `calls` requests
 * after `initialize`, and writes {@link slowSessionLine} to this worker's
 * stderr when it was slow.
 */
function runSession(
  session: { bin: string; args: string[]; lines: string[] },
  calls: number,
  cwd: string,
): SpawnSyncReturns<string> {
  const started = performance.now();
  const run = spawnSync(process.execPath, [SERVE_SESSION], {
    input: JSON.stringify(session),
    encoding: "utf8",
    timeout: 120_000,
    // Node keeps 1 MiB of a child's output by default and cuts the rest; a
    // board read late in a full suite runs past that.
    maxBuffer: SERVE_OUTPUT_BYTES,
    env: cliEnv(),
    cwd,
  });
  const slow = slowSessionLine(
    performance.now() - started,
    run.stderr ?? "",
    calls,
  );
  if (slow !== null) process.stderr.write(slow);
  return run;
}

/** One tool call: its name and its arguments. */
export type WorkCall = readonly [tool: string, args: Record<string, unknown>];

/** A tool call's whole result, as serve answered it. */
export interface CallResult {
  structuredContent?: unknown;
  content?: { type: string; text?: string }[];
  isError?: boolean;
}

interface RpcAnswer {
  id?: number;
  result?: CallResult;
  error?: { message?: string };
}

/**
 * The environment the product's own CLI runs in against the devserver's data
 * dir: serve refuses to start with no embedding route declared, and no call
 * made through it embeds.
 */
export function cliEnv(): NodeJS.ProcessEnv {
  return {
    PATH: process.env.PATH ?? "",
    ...embeddingsDeclarationEnv,
    HYLLA_DATA_DIR: dataDir(),
  };
}

/**
 * The data dir whose `work.db` the devserver serves (`playwright.config.ts`);
 * one in this checkout outside the e2e run folders is refused
 * (`refuseDataDirInCheckout`).
 */
function dataDir(): string {
  const workDb = process.env.HYLLA_WORK_DB;
  if (workDb === undefined || workDb === "")
    throw new Error(
      "HYLLA_WORK_DB is unset: playwright.config.ts exports it; run the suite through it",
    );
  const dir = path.dirname(workDb);
  refuseDataDirInCheckout(dir, "the data dir the CLI writes");
  return dir;
}

/**
 * The folder a `hylla serve` starts in when the test names none
 * (`takeServeFolder`), refused if it is in this checkout.
 */
export function serveFolder(): string {
  const folder = takeServeFolder();
  refuseInCheckout(folder, "the folder hylla serve starts in");
  return folder;
}

/**
 * Runs `calls` in one serve session, strictly in order: each call starts only
 * once the one before it has answered, because a later call may name what an
 * earlier one created. Returns each structured result. A refused call throws
 * with the server's own message, and a `cwd` in this checkout is refused
 * before serve starts (`refuseInCheckout`).
 */
export function workWrites(
  calls: readonly WorkCall[],
  /** A card's own agent, for the tools only a card-pinned serve answers. */
  pin?: { cardKey: string; agentId: string },
  /** The folder serve starts in: the project an orchestrator works in. */
  cwd: string = serveFolder(),
): unknown[] {
  return workResults(calls, pin, cwd).map((r) => r.structuredContent);
}

/**
 * {@link workWrites}, returning each call's whole result: a settings call
 * answers in its text alone, saying it waits for the person. Calls run one
 * after another in one session, as {@link workWrites}' do.
 *
 * The session blocks this Playwright worker until serve ends. While it
 * blocks, a page's `page.route` handlers do not run, so none of their
 * requests go on, and the page's polls look stalled. A session that slow
 * writes {@link slowSessionLine} to stderr, so the trace shows whether the
 * time went to starting serve or to the board.
 */
export function workResults(
  calls: readonly WorkCall[],
  pin?: { cardKey: string; agentId: string },
  cwd: string = serveFolder(),
): CallResult[] {
  refuseInCheckout(cwd, "the folder hylla serve starts in");
  const lines = [
    {
      jsonrpc: "2.0",
      id: 1,
      method: "initialize",
      params: {
        protocolVersion: "2025-11-25",
        capabilities: {},
        clientInfo: { name: "hylla-e2e-work-writes", version: "0.1.0" },
      },
    },
    { jsonrpc: "2.0", method: "notifications/initialized" },
    ...calls.map(([name, args], i) => ({
      jsonrpc: "2.0",
      id: i + 2,
      method: "tools/call",
      params: { name, arguments: args },
    })),
  ];
  const args =
    pin === undefined
      ? ["serve"]
      : ["serve", "--card-id", pin.cardKey, "--agent-id", pin.agentId];
  // Through `serve-session.ts`, which sends each call only once the one
  // before it has answered, and closes serve's input only once every call has
  // answered: closed early, serve drops answers still in flight.
  const session = {
    bin: pinnedBinary(HYLLA_CLI),
    args,
    lines: lines.map((l) => JSON.stringify(l)),
  };
  const run = runSession(session, calls.length, cwd);
  // A cut-off, timed-out or unstarted serve says so, never a half-read line.
  if (run.error !== undefined)
    throw new Error(
      `hylla serve failed: ${run.error.message}; stderr: ${(run.stderr ?? "").slice(-2000)}`,
    );
  const answers = new Map<number, RpcAnswer>();
  for (const line of (run.stdout ?? "").split("\n")) {
    if (!line.startsWith("{")) continue;
    const answer = JSON.parse(line) as RpcAnswer;
    if (typeof answer.id === "number") answers.set(answer.id, answer);
  }
  return calls.map(([name], i) => {
    const answer = answers.get(i + 2);
    if (answer === undefined)
      throw new Error(
        `hylla serve gave no answer to ${name}; stderr: ${(run.stderr ?? "").slice(-2000)}`,
      );
    if (answer.error !== undefined)
      throw new Error(`${name} refused: ${answer.error.message}`);
    return answer.result ?? {};
  });
}

/** Declares one settings row through the product's own CLI. */
export function settingsSet(key: string, value: unknown): void {
  const cwd = serveFolder();
  const set = spawnSync(
    pinnedBinary(HYLLA_CLI),
    ["settings", "set", key, JSON.stringify(value)],
    { env: cliEnv(), cwd, encoding: "utf8", timeout: 60_000 },
  );
  if (set.error !== undefined || set.status !== 0)
    throw new Error(
      `hylla settings set ${key} failed: ${set.error?.message ?? `status ${set.status}`}; stderr: ${(set.stderr ?? "").slice(-2000)}`,
    );
}

/** How long a session's serve may take to answer its start. */
const SESSION_START_MS = 120_000;

/** A session {@link connectSession} holds connected until it is ended. */
export interface ConnectedSession {
  /** Ends the session and waits for its serve to exit. */
  end(): Promise<void>;
}

/**
 * A session that connects to the board as `name` and stays connected until
 * it is ended. The board knows the name from then on, and the person may take
 * it off the list once it ends. The pickers offer it only while it is
 * connected: they offer only the names an agent holds now.
 */
export async function connectSession(name: string): Promise<ConnectedSession> {
  const cwd = serveFolder();
  refuseInCheckout(cwd, "the folder hylla serve starts in");
  const serve = spawn(
    pinnedBinary(HYLLA_CLI),
    ["serve", "--board-channel", name],
    { env: cliEnv(), cwd, stdio: ["pipe", "pipe", "pipe"] },
  );
  // A serve that never started has no exit to wait for.
  const exited = new Promise<void>((resolve) => {
    serve.once("exit", () => resolve());
    serve.once("error", () => resolve());
  });
  serve.stdin.on("error", () => {
    // A serve that ended refuses its input; why it ended is said below.
  });
  const end = async (): Promise<void> => {
    serve.stdin.end();
    serve.kill();
    await exited;
  };
  let stderr = "";
  serve.stderr.setEncoding("utf8");
  serve.stderr.on("data", (chunk: string) => {
    stderr = (stderr + chunk).slice(-2000);
  });
  const failed = (why: string) =>
    new Error(`hylla serve --board-channel ${name} ${why}; stderr: ${stderr}`);
  // Answered only once serve holds the name's lock and has bound it. Its
  // output is read for as long as it runs, so serve never blocks on a full
  // pipe.
  const started = new Promise<void>((resolve, reject) => {
    let buffered = "";
    let answered = false;
    const timer = setTimeout(
      () => settle(failed(`gave no answer in ${SESSION_START_MS} ms`)),
      SESSION_START_MS,
    );
    function settle(error?: Error): void {
      answered = true;
      buffered = "";
      clearTimeout(timer);
      if (error === undefined) resolve();
      else reject(error);
    }
    serve.stdout.setEncoding("utf8");
    serve.stdout.on("data", (chunk: string) => {
      if (answered) return;
      buffered += chunk;
      let nl = buffered.indexOf("\n");
      while (nl >= 0 && !answered) {
        const line = buffered.slice(0, nl);
        buffered = buffered.slice(nl + 1);
        nl = buffered.indexOf("\n");
        if (!line.startsWith("{")) continue;
        const answer = JSON.parse(line) as RpcAnswer;
        if (answer.id !== 1) continue;
        settle(
          answer.error === undefined
            ? undefined
            : failed(`refused its start: ${answer.error.message}`),
        );
      }
    });
    serve.once("exit", (code) => {
      if (!answered) settle(failed(`ended with ${code} before it started`));
    });
    serve.once("error", (e) => {
      if (!answered) settle(failed(`did not start: ${e.message}`));
    });
  });
  const initialize = {
    jsonrpc: "2.0",
    id: 1,
    method: "initialize",
    params: {
      protocolVersion: "2025-11-25",
      capabilities: {},
      clientInfo: { name: "hylla-e2e-session", version: "0.1.0" },
    },
  };
  serve.stdin.write(`${JSON.stringify(initialize)}\n`);
  try {
    await started;
  } catch (e) {
    await end();
    throw e;
  }
  const initialized = { jsonrpc: "2.0", method: "notifications/initialized" };
  serve.stdin.write(`${JSON.stringify(initialized)}\n`);
  return { end };
}

/** Posts `names` to the dev server's `path`, throwing with its answer when refused. */
async function postNames(
  request: APIRequestContext,
  path: string,
  names: readonly string[],
): Promise<void> {
  const res = await request.post(`${BACKEND_URL}${path}`, {
    data: { names },
  });
  if (!res.ok())
    throw new Error(`${path} answered ${res.status()}: ${await res.text()}`);
}

/**
 * Has the dev server hold each of `names` and bind it, as a connected
 * session's is, with no serve behind it. The pickers offer each until
 * {@link releaseNames} lets it go.
 */
export async function holdNames(
  request: APIRequestContext,
  names: readonly string[],
): Promise<void> {
  await postNames(request, "/test_names_hold", names);
}

/**
 * Lets go of names {@link holdNames} held. Each stays on the board, and the
 * person may take it off the list, as an ended session's.
 */
export async function releaseNames(
  request: APIRequestContext,
  names: readonly string[],
): Promise<void> {
  await postNames(request, "/test_names_release", names);
}

/** One call, for the common case; `cwd` as {@link workWrites}'. */
export function workWrite(
  tool: string,
  args: Record<string, unknown>,
  cwd?: string,
): unknown {
  return workWrites([[tool, args]], undefined, cwd)[0];
}
