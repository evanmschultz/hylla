import { spawn } from "node:child_process";

/**
 * Starts the wrapper as `spawnOwned` does, waits until its command says it
 * runs, then exits at once with no clean-up: the death of the test parent.
 * The wrapper and its command keep this process's stderr, which the test
 * holds, so the test sees their end when that pipe closes.
 */
const [wrapper, ...command] = process.argv.slice(2);
const child = spawn(process.execPath, [wrapper, ...command], {
  detached: true,
  stdio: ["ignore", "pipe", "inherit", "pipe"],
});
let seen = "";
child.stdout.on("data", (chunk) => {
  seen += chunk;
  if (seen.includes("OWNED_STARTED"))
    process.stdout.write("OWNED_STARTED\n", () => process.exit(0));
});
