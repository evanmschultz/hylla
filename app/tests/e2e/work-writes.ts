import { spawn, spawnSync } from "node:child_process";
import path from "node:path";
import { refuseDataDirInCheckout, refuseInCheckout } from "../checkout-own";
import { HYLLA_CLI, pinnedBinary } from "../e2e-bins";
import { takeServeFolder } from "../serve-folder";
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
export interface OwnedBoardRoute {
  dataDir: string;
  providerBase: string;
}

export function cliEnv(owned?: OwnedBoardRoute): NodeJS.ProcessEnv {
  const dir = owned?.dataDir ?? dataDir();
  refuseDataDirInCheckout(dir, "the data dir the CLI writes");
  return {
    PATH: process.env.PATH ?? "",
    ...embeddingsDeclarationEnv,
    ...(owned
      ? { HYLLA_PROVIDERS__FIXTURE__BASE_URL: owned.providerBase }
      : {}),
    HYLLA_DATA_DIR: dir,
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
  owned?: OwnedBoardRoute,
): unknown[] {
  return workResults(calls, pin, cwd, owned).map((r) => r.structuredContent);
}

/**
 * {@link workWrites}, returning each call's whole result: a settings call
 * answers in its text alone, saying it waits for the person. Calls run one
 * after another in one session, as {@link workWrites}' do.
 */
export function workResults(
  calls: readonly WorkCall[],
  pin?: { cardKey: string; agentId: string },
  cwd: string = serveFolder(),
  owned?: OwnedBoardRoute,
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
  const run = spawnSync(process.execPath, [SERVE_SESSION], {
    input: JSON.stringify(session),
    encoding: "utf8",
    timeout: 120_000,
    // Node keeps 1 MiB of a child's output by default and cuts the rest; a
    // board read late in a full suite runs past that.
    maxBuffer: SERVE_OUTPUT_BYTES,
    env: cliEnv(owned),
    cwd,
  });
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

/**
 * A session that connects to the board as `name` and ends: the board knows
 * it from then on, so the person's pickers offer it, as they offer every
 * session that connected lately.
 */
export function connectSession(name: string): void {
  const cwd = serveFolder();
  refuseInCheckout(cwd, "the folder hylla serve starts in");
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
  // One read after the start, answered only once serve has taken the start
  // and bound the name: the input stays open until it answers.
  const read = {
    jsonrpc: "2.0",
    id: 2,
    method: "tools/call",
    params: { name: "hylla_board_columns", arguments: {} },
  };
  const session = {
    bin: pinnedBinary(HYLLA_CLI),
    args: ["serve", "--board-channel", name],
    lines: [
      initialize,
      { jsonrpc: "2.0", method: "notifications/initialized" },
      read,
    ].map((l) => JSON.stringify(l)),
  };
  const run = spawnSync(process.execPath, [SERVE_SESSION], {
    input: JSON.stringify(session),
    encoding: "utf8",
    timeout: 120_000,
    maxBuffer: SERVE_OUTPUT_BYTES,
    env: cliEnv(),
    cwd,
  });
  if (run.error !== undefined || run.status !== 0)
    throw new Error(
      `hylla serve --board-channel ${name} failed: ${run.error?.message ?? `status ${run.status}`}; stderr: ${(run.stderr ?? "").slice(-2000)}`,
    );
}

/** Leaves the event loop free for an owned loopback provider to answer. */
export async function ownedWorkWrite(
  tool: string,
  args: Record<string, unknown>,
  owned: OwnedBoardRoute,
): Promise<unknown> {
  const input = [
    {
      jsonrpc: "2.0",
      id: 1,
      method: "initialize",
      params: {
        protocolVersion: "2025-11-25",
        capabilities: {},
        clientInfo: { name: "hylla-e2e-owned-write", version: "0.1.0" },
      },
    },
    { jsonrpc: "2.0", method: "notifications/initialized" },
    {
      jsonrpc: "2.0",
      id: 2,
      method: "tools/call",
      params: { name: tool, arguments: args },
    },
  ];
  const cwd = serveFolder();
  refuseInCheckout(cwd, "the folder hylla serve starts in");
  const child = spawn(process.execPath, [SERVE_SESSION], {
    env: cliEnv(owned),
    cwd,
    timeout: 120_000,
    stdio: ["pipe", "pipe", "pipe"],
  });
  let stdout = "";
  let stderr = "";
  child.stdout.setEncoding("utf8").on("data", (chunk: string) => {
    stdout += chunk;
  });
  child.stderr.setEncoding("utf8").on("data", (chunk: string) => {
    stderr += chunk;
  });
  const closed = new Promise<void>((resolve, reject) => {
    child.once("error", reject);
    child.once("close", (code) =>
      code === 0
        ? resolve()
        : reject(new Error(`owned serve exited ${code}: ${stderr}`)),
    );
  });
  child.stdin.end(
    JSON.stringify({
      bin: pinnedBinary(HYLLA_CLI),
      args: ["serve"],
      input: `${input.map((line) => JSON.stringify(line)).join("\n")}\n`,
      ids: [1, 2],
    }),
  );
  await closed;
  const answer = stdout
    .split("\n")
    .filter((line) => line.startsWith("{"))
    .map((line) => JSON.parse(line) as RpcAnswer)
    .find((row) => row.id === 2);
  if (!answer || answer.error || answer.result?.isError)
    throw new Error(`${tool} failed: ${JSON.stringify(answer)}; ${stderr}`);
  return answer.result?.structuredContent;
}

/** One call, for the common case; `cwd` as {@link workWrites}'. */
export function workWrite(
  tool: string,
  args: Record<string, unknown>,
  cwd?: string,
  owned?: OwnedBoardRoute,
): unknown {
  return workWrites([[tool, args]], undefined, cwd, owned)[0];
}
