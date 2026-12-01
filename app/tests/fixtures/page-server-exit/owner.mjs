import { spawn } from "node:child_process";
import { supervise } from "../../page-server.mjs";

const [mode, failureFile] = process.argv.slice(2);

/** The line a graceful child prints once it runs, so this process can stop itself. */
const RUNNING = "PAGE_SERVER_CHILD_RUNNING";

/**
 * Starts the child and watches its stdout. Graceful modes stop the supervisor
 * the way a runner's teardown does: this process, which holds the child and
 * runs the supervisor, signals itself once the child runs.
 */
function spawnChild(...how) {
  const child = spawn(...how);
  if (mode === "error-then-exit") {
    // Node reports a child's failure and its exit as separate events, and a child
    // can give both; this real child gets a real `error` ahead of its real exit.
    setImmediate(() => child.emit("error", new Error("first cause")));
  }
  if (mode === "graceful" || mode === "graceful-int") {
    let seen = "";
    const onData = (chunk) => {
      seen += chunk;
      if (!seen.includes(RUNNING)) return;
      child.stdout.off("data", onData);
      process.kill(process.pid, mode === "graceful" ? "SIGTERM" : "SIGINT");
    };
    child.stdout.on("data", onData);
  }
  return child;
}

const result = await supervise({
  command: mode === "spawn-error" ? "/hylla-owned-missing-node" : process.execPath,
  spawnChild,
  args: [
    ...(mode === "flag" ? ["--no-turbo-fast-api-calls"] : []),
    "-e",
    mode === "flag"
      ? 'console.log("CHILD_NODE_FLAGS=" + process.execArgv.join(" ")); process.exit(23)'
      : mode === "error-then-exit"
        ? "setTimeout(() => process.exit(23), 100)"
        : mode === "graceful" || mode === "graceful-int"
          ? `console.log(${JSON.stringify(RUNNING)}); setTimeout(() => process.exit(91), 1000)`
          : mode === "diagnostics"
            ? 'process.stderr.write("PREFIX\\nabort: split "); setTimeout(() => process.stderr.write("cause\\n" + "x".repeat(20000) + "FINAL_MARKER\\n", () => process.exit(23)), 10)'
            : mode === "first-cause"
              ? 'process.stderr.write("abort: first cause\\n"); setTimeout(() => process.stderr.write("more words\\n"), 50); setTimeout(() => process.stderr.write("abort: later cause\\n", () => process.exit(23)), 100)'
              : mode === "fatal"
                ? 'process.stderr.write("FATAL ERROR: Reached heap limit\\n", () => process.exit(23))'
                : "process.exit(23)",
  ],
  failureFile,
});
console.log(JSON.stringify({
  result,
  sigtermListeners: process.listenerCount("SIGTERM"),
  sigintListeners: process.listenerCount("SIGINT"),
}));
process.exitCode = result;
