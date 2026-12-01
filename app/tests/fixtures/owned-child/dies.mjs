import { spawn } from "node:child_process";
import { closeSync, openSync } from "node:fs";

/**
 * Stands in for the wrapper: starts the command as the wrapper does, then
 * exits at once with no group action, as a wrapper killed from outside
 * would. The real wrapper has no input that skips its clean-up.
 */
const [file, ...args] = process.argv.slice(2);
const devNull = openSync("/dev/null", "r");
const command = spawn(file, args, {
  stdio: ["inherit", "inherit", "inherit", devNull],
});
closeSync(devNull);
command.once("spawn", () => process.exit(0));
