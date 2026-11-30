/**
 * Runs one command in a process group this wrapper leads, and ends that group
 * itself. The test that starts it (`spawnOwned` in `owned-process.ts`) sends
 * no signal. It closes the stop pipe on fd 3, or the command ends by itself;
 * the wrapper then signals only the group it is in (pid 0, which names the
 * sender's own group), which it holds by being its leader: TERM, then KILL,
 * which ends the wrapper too. Between them it waits for the command, up to the
 * stop wait; a command that has already ended gets no wait, so what it left in
 * the group gets TERM and then KILL at once. So no member of the group
 * outlives its owner by the wrapper's choice.
 *
 * Not covered: a member that left the group (a process that starts its own
 * session, as Playwright does for its web servers and browsers), and a wrapper
 * killed from outside. The test sees such a leak only while the process holds
 * one of the wrapper's output pipes; one that holds none outlives it unseen.
 * Nothing signals it. A command that ends such members in its own teardown
 * needs a TERM wait long enough for that teardown.
 *
 * Usage: node owned-child.mjs [--stop-wait-ms=<n>] <command> [args…], with
 * the stop pipe on fd 3.
 * It reports on the stop pipe, one JSON line each:
 *   {"ended":{"code":…,"signal":…}}  the command's own end
 *   {"refused":"…"}                  the command was never started
 */
import { spawn } from "node:child_process";
import { closeSync, openSync } from "node:fs";
import { Socket } from "node:net";

/** It cannot prove it leads its own group, or has no stop pipe: it started nothing. */
const SETUP_FAILED = 70;
/** The command could not be started. */
const START_FAILED = 71;
const PS_BOUND_MS = 5_000;
/** How long the command gets after TERM before KILL ends the group, unless the caller names a time. */
const DEFAULT_STOP_WAIT_MS = 3_000;
const REPORT_BOUND_MS = 1_000;

const given = process.argv.slice(2);
const waitArg = /^--stop-wait-ms=(\d+)$/.exec(given[0] ?? "");
if (waitArg) given.shift();
const STOP_WAIT_MS = waitArg ? Number(waitArg[1]) : DEFAULT_STOP_WAIT_MS;
const [file, ...args] = given;

/** "starting" until the command runs; "stopping" is entered once. */
let phase = "starting";
/** @type {import("node:child_process").ChildProcess | undefined} */
let command;
/** @type {{ code: number | null, signal: string | null } | undefined} */
let ended;
let reportedEnd = false;
let startFailed = false;
/** @type {() => void} */
let commandGone = () => {};
const gone = new Promise((resolve) => {
  commandGone = () => resolve(undefined);
});
/** @type {Socket | undefined} */
let pipe;

function say(line) {
  process.stderr.write(`[owned-child] ${line}\n`);
}

/** One report line on the stop pipe; a dead pipe or a slow one is not waited for. */
function report(entry) {
  return new Promise((resolve) => {
    if (!pipe || pipe.destroyed || !pipe.writable) return resolve(undefined);
    const timer = setTimeout(resolve, REPORT_BOUND_MS);
    pipe.write(`${JSON.stringify(entry)}\n`, () => {
      clearTimeout(timer);
      resolve(undefined);
    });
  });
}

async function reportEnd() {
  if (!ended || reportedEnd) return;
  reportedEnd = true;
  await report({ ended });
}

/** Leaves with no group signal: either the group is not proven ours, or nothing runs in it. */
async function leave(code, why) {
  say(why);
  await report({ refused: why });
  process.stderr.write("", () => process.exit(code));
}

function stop() {
  if (phase === "stopping") return;
  const was = phase;
  phase = "stopping";
  // While starting, the start path sees the phase and starts nothing.
  if (was === "running") void endGroup();
}

/**
 * Ends the group this wrapper leads; reached only after the group check passed.
 * The wait between TERM and KILL is for the command alone: once it has ended,
 * KILL follows TERM at once.
 */
async function endGroup() {
  await reportEnd();
  process.kill(0, "SIGTERM");
  await Promise.race([
    gone,
    new Promise((resolve) => setTimeout(resolve, STOP_WAIT_MS)),
  ]);
  await reportEnd();
  if (!ended) {
    say(`${file} did not end within ${STOP_WAIT_MS}ms of TERM; KILL ends the group`);
    // The KILL ends this process too: the line goes out first, as in leave().
    await new Promise((resolve) => {
      const timer = setTimeout(resolve, REPORT_BOUND_MS);
      process.stderr.write("", () => {
        clearTimeout(timer);
        resolve(undefined);
      });
    });
  }
  process.kill(0, "SIGKILL");
}

/** This process's group number, read by `/bin/ps` for this pid alone. */
function readOwnGroup() {
  return new Promise((resolve) => {
    let settled = false;
    const done = (answer) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve(answer);
    };
    // Past the bound the wrapper leaves; ps is not signalled.
    const timer = setTimeout(
      () => done({ error: `/bin/ps gave no answer within ${PS_BOUND_MS}ms` }),
      PS_BOUND_MS,
    );
    let out = "";
    // fd 3 of ps is /dev/null, as the command's is, so ps never holds the stop pipe.
    const devNull = openSync("/dev/null", "r");
    let ps;
    try {
      ps = spawn("/bin/ps", ["-o", "pgid=", "-p", String(process.pid)], {
        stdio: ["ignore", "pipe", "ignore", devNull],
      });
    } catch (error) {
      return done({ error: `/bin/ps could not start: ${error.message}` });
    } finally {
      closeSync(devNull);
    }
    ps.stdout.setEncoding("utf8");
    ps.stdout.on("data", (chunk) => {
      out += chunk;
    });
    ps.once("error", (error) => done({ error: `/bin/ps failed: ${error.message}` }));
    ps.once("close", (code, signal) => {
      if (code !== 0) return done({ error: `/bin/ps ended ${code}/${signal}` });
      const match = /^\s*(\d+)\s*$/.exec(out);
      if (!match) return done({ error: `/bin/ps answered ${JSON.stringify(out)}` });
      done({ group: Number(match[1]) });
    });
  });
}

async function main() {
  // Armed before anything starts: the group TERM below reaches this process too.
  process.on("SIGTERM", stop);
  try {
    pipe = new Socket({ fd: 3, readable: true, writable: true, allowHalfOpen: true });
  } catch (error) {
    return leave(SETUP_FAILED, `no stop pipe on fd 3 (${error.message}); started nothing`);
  }
  pipe.on("end", stop);
  pipe.on("close", stop);
  pipe.on("error", stop);
  pipe.resume();
  // The pipe once more, now that its listeners are on.
  if (pipe.destroyed || pipe.readableEnded) stop();
  if (!file) return leave(SETUP_FAILED, "no command given; started nothing");
  const own = await readOwnGroup();
  if (own.error !== undefined)
    return leave(SETUP_FAILED, `cannot read its own group: ${own.error}; started nothing`);
  if (own.group !== process.pid)
    return leave(
      SETUP_FAILED,
      `does not lead its own group (group ${own.group}, pid ${process.pid}): it must be started detached; started nothing`,
    );
  if (phase !== "starting")
    return leave(0, "stopped before the command started; started nothing");
  // fd 3 of the command is /dev/null, so the stop pipe never reaches it.
  const devNull = openSync("/dev/null", "r");
  try {
    command = spawn(file, args, { stdio: ["inherit", "inherit", "inherit", devNull] });
  } catch (error) {
    return leave(START_FAILED, `could not start ${file}: ${error.message}`);
  } finally {
    closeSync(devNull);
  }
  phase = "running";
  command.once("error", (error) => {
    // Only a start can fail here: this wrapper sends its command nothing by handle.
    if (command?.pid !== undefined) return;
    startFailed = true;
    // Nothing runs in the group: a stop now must not signal it.
    phase = "stopping";
    commandGone();
    void leave(START_FAILED, `could not start ${file}: ${error.message}`);
  });
  command.once("exit", (code, signal) => {
    if (startFailed) return;
    ended = { code, signal };
    commandGone();
    stop();
    // Already stopping: endGroup is waiting on `gone`.
  });
}

await main();
