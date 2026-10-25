import { Channel } from "./channel.ts";

const cli = process.env.HYLLA_SIM_RECIPIENT_CLI;
const cwd = process.env.HYLLA_SIM_RECIPIENT_CWD;
const raw = process.env.HYLLA_SIM_RECIPIENT_ENV;
if (!cli || !cwd || !raw)
  throw new Error("launch through simulator-recipient.py");
const env = JSON.parse(raw) as NodeJS.ProcessEnv;
const channel = await Channel.start("realapp-peer", cli, env, cwd);
let emitted = 0;
const timer = setInterval(() => {
  for (; emitted < channel.events.length; emitted++)
    console.log(
      JSON.stringify({ kind: "recipient-event", ...channel.events[emitted] }),
    );
}, 200);
let stopping = false;
function stop(): void {
  if (stopping) return;
  stopping = true;
  clearInterval(timer);
  channel.stop();
  process.exitCode = 0;
}
process.on("SIGTERM", stop);
process.on("SIGINT", stop);
process.stdin.resume();
process.stdin.on("end", stop);
console.log("recipient ready: realapp-peer; close stdin to stop");
