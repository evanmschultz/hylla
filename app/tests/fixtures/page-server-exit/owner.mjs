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
  args: [
    "-e",
    mode === "graceful" || mode === "graceful-int"
      ? `process.kill(process.ppid, "${mode === "graceful" ? "SIGTERM" : "SIGINT"}"); setTimeout(() => process.exit(91), 1000)`
      : mode === "diagnostics"
        ? 'process.stderr.write("PREFIX\\nabort: split "); setTimeout(() => process.stderr.write("cause\\n" + "x".repeat(20000) + "FINAL_MARKER\\n", () => process.exit(23)), 10)'
        : "process.exit(23)",
  ],
  ownerPid: process.pid,
  failureFile,
});
try {
  if (mode !== "graceful" && mode !== "graceful-int") await interruption;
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
