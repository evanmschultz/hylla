import { spawn } from "node:child_process";

/** When this script's first line ran, on this process's own clock. */
const scriptMs = performance.now();

/**
 * One `hylla serve` session for `work-writes.ts`, run as its own process so
 * the helper can stay synchronous for its many callers.
 *
 * WHY not `spawnSync` with `input`: that closes serve's input the moment the
 * calls are written, and rmcp then waits only a bounded time for replies still
 * in flight before dropping them, so a loaded machine lost answers. Here the
 * input stays open until every request has answered, and only then closes.
 *
 * WHY one request at a time: rmcp runs the requests it has read concurrently,
 * so a call naming what an earlier call creates could run first and be
 * refused. Each request is sent only once the one before it has answered; a
 * notification goes as soon as the request before it has answered.
 *
 * Reads `{ bin, args, lines }` as JSON on stdin, where each line is one
 * JSON-RPC message and a request is a line with a numeric `id`; passes serve's
 * stdout through unchanged and exits with serve's code.
 *
 * When serve closes, writes one `serve-session: times {…}` line to stderr:
 * when this script ran, when serve was spawned, when serve first answered a
 * request, and when serve closed, all in ms on `performance.now()`. The
 * helper reads it to tell a slow start from a slow board.
 */

interface Session {
  bin: string;
  args: string[];
  lines: string[];
}

const chunks: Buffer[] = [];
for await (const chunk of process.stdin) chunks.push(chunk as Buffer);
const session = JSON.parse(Buffer.concat(chunks).toString("utf8")) as Session;

/** Each line's request id, or `undefined` for a notification. */
const lineIds = session.lines.map((line) => {
  const id = (JSON.parse(line) as { id?: unknown }).id;
  if (id === undefined) return undefined;
  if (typeof id !== "number")
    throw new Error(`serve-session: request id must be a number: ${line}`);
  return id;
});

const waiting = new Set(lineIds.filter((id): id is number => id !== undefined));
const spawnMs = performance.now();
const serve = spawn(session.bin, session.args, {
  stdio: ["pipe", "pipe", "inherit"],
});
/** When serve first answered a request, if it has. */
let firstAnswerMs: number | null = null;

// The helper's own timeout ends this process; serve must go with it, and the
// helper's error should say which answers never came.
process.once("SIGTERM", () => {
  process.stderr.write(
    `serve-session: stopped with no answer yet to ids ${[...waiting].join(", ")}\n`,
  );
  serve.kill("SIGTERM");
  process.exit(1);
});

serve.on("error", (error) => {
  process.stderr.write(
    `serve-session: ${session.bin} failed: ${error.message}\n`,
  );
  process.exit(1);
});

// A serve that exits early leaves its input closed under us; that exit, and
// the answers it never gave, are what the helper reports.
serve.stdin.on("error", (error) => {
  process.stderr.write(`serve-session: writing to serve: ${error.message}\n`);
});

/** The next line to send. */
let next = 0;
/** The request sent and not yet answered, if any. */
let pending: number | undefined;

/** Sends lines up to and including the next request, then waits for it. */
function sendNext(): void {
  while (pending === undefined && next < session.lines.length) {
    const id = lineIds[next];
    serve.stdin.write(`${session.lines[next]}\n`);
    next += 1;
    if (id !== undefined) pending = id;
  }
  if (pending === undefined && waiting.size === 0 && !serve.stdin.writableEnded)
    serve.stdin.end();
}

let partial = "";
serve.stdout.setEncoding("utf8");
serve.stdout.on("data", (chunk: string) => {
  process.stdout.write(chunk);
  partial += chunk;
  const lines = partial.split("\n");
  partial = lines.pop() ?? "";
  for (const line of lines) {
    if (!line.startsWith("{")) continue;
    let id: unknown;
    try {
      id = (JSON.parse(line) as { id?: unknown }).id;
    } catch {
      // The helper parses every line again and fails loud on this one.
      continue;
    }
    if (typeof id !== "number") continue;
    firstAnswerMs ??= performance.now();
    waiting.delete(id);
    if (id === pending) pending = undefined;
  }
  sendNext();
});

serve.on("close", (code, signal) => {
  const times = {
    scriptMs,
    spawnMs,
    firstAnswerMs,
    closeMs: performance.now(),
  };
  process.stderr.write(`serve-session: times ${JSON.stringify(times)}\n`);
  if (signal !== null)
    process.stderr.write(`serve-session: serve ended on ${signal}\n`);
  process.exitCode = code ?? 1;
});

sendNext();
