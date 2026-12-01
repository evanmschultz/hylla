import { spawn } from "node:child_process";

/**
 * Starts the wrapper without `detached`, inside this holder's group, which
 * the test made for it. The wrapper must start nothing there. Were its group
 * check broken, its group signal would reach only this holder and the wrapper.
 * Prints how the wrapper ended.
 */
const [wrapper, ...command] = process.argv.slice(2);
const child = spawn(process.execPath, [wrapper, ...command], {
  stdio: ["ignore", "inherit", "inherit", "pipe"],
});
child.stdio[3].resume();
child.once("close", (code, signal) => {
  console.log(JSON.stringify({ wrapper: { code, signal } }));
});
