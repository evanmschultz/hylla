import { spawn } from "node:child_process";
import { supervise } from "../../page-server.mjs";

const [mode, failureFile] = process.argv.slice(2);
let interrupted = false;
let timer;
const interruption = new Promise((resolve, reject) => {
  timer = setTimeout(() => reject(new Error("owned interrupt not received")), 1_000);
  if (mode !== "graceful-int") {
    process.once("SIGINT", () => {
      interrupted = true;
      console.log("OWNED_RUNNER_INTERRUPTED");
      resolve();
    });
  }
});
const result = await supervise({
  command: mode === "spawn-error" ? "/hylla-owned-missing-node" : process.execPath,
  // Node reports a child's failure and its exit as separate events, and a child
  // can give both; this real child gets a real `error` ahead of its real exit.
  spawnChild:
    mode === "error-then-exit"
      ? (...how) => {
          const child = spawn(...how);
          setImmediate(() => child.emit("error", new Error("first cause")));
          return child;
        }
      : undefined,
  args: [
    ...(mode === "flag" ? ["--no-turbo-fast-api-calls"] : []),
    "-e",
    mode === "flag"
      ? 'console.log("CHILD_NODE_FLAGS=" + process.execArgv.join(" ")); process.exit(23)'
      : mode === "error-then-exit"
        ? "setTimeout(() => process.exit(23), 100)"
        : mode === "graceful" || mode === "graceful-int"
          ? `process.kill(process.ppid, "${mode === "graceful" ? "SIGTERM" : "SIGINT"}"); setTimeout(() => process.exit(91), 1000)`
          : mode === "diagnostics"
            ? 'process.stderr.write("PREFIX\\nabort: split "); setTimeout(() => process.stderr.write("cause\\n" + "x".repeat(20000) + "FINAL_MARKER\\n", () => process.exit(23)), 10)'
            : mode === "first-cause"
              ? 'process.stderr.write("abort: first cause\\n"); setTimeout(() => process.stderr.write("more words\\n"), 50); setTimeout(() => process.stderr.write("abort: later cause\\n", () => process.exit(23)), 100)'
              : mode === "fatal"
                ? 'process.stderr.write("FATAL ERROR: Reached heap limit\\n", () => process.exit(23))'
                : "process.exit(23)",
  ],
  // No real process: a number no process can hold, then a value `kill` refuses.
  ownerPid:
    mode === "owner-gone"
      ? 2147483646
      : mode === "owner-unreachable"
        ? "not a pid"
        : process.pid,
  failureFile,
});
try {
  if (!["graceful", "graceful-int", "owner-gone", "owner-unreachable"].includes(mode))
    await interruption;
} finally {
  clearTimeout(timer);
}
console.log(JSON.stringify({
  result,
  interrupted,
  sigtermListeners: process.listenerCount("SIGTERM"),
  sigintListeners: process.listenerCount("SIGINT"),
}));
process.exitCode = result;
