import { existsSync, readFileSync, realpathSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { Channel } from "./channel.ts";

const safePath = "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin";

// Python verifies resource ownership; this internal child checks its launch configuration.
export function recipientConfig(source: NodeJS.ProcessEnv): {
  cli: string;
  cwd: string;
  env: NodeJS.ProcessEnv;
} {
  const cli = source.HYLLA_SIM_RECIPIENT_CLI;
  const cwd = source.HYLLA_SIM_RECIPIENT_CWD;
  const raw = source.HYLLA_SIM_RECIPIENT_ENV;
  if (!cli || !cwd || !raw || !path.isAbsolute(cli) || !path.isAbsolute(cwd))
    throw new Error("launch through simulator-recipient.py");
  const parsed: unknown = JSON.parse(raw);
  if (!parsed || typeof parsed !== "object" || Array.isArray(parsed))
    throw new Error("recipient environment must be an object");
  const env = parsed as NodeJS.ProcessEnv;
  const home = path.dirname(cwd);
  const base = path.dirname(home);
  const data = path.join(base, "data");
  const expected: NodeJS.ProcessEnv = {
    PATH: safePath,
    LANG: "en_US.UTF-8",
    HOME: home,
    ZDOTDIR: home,
    XDG_CONFIG_HOME: path.join(home, ".config"),
    XDG_CACHE_HOME: path.join(home, ".cache"),
    XDG_DATA_HOME: path.join(home, ".local", "share"),
    XDG_STATE_HOME: path.join(home, ".local", "state"),
    HISTFILE: path.join(home, ".zsh_history"),
    HYLLA_DATA_DIR: data,
    HYLLA_TEST_NO_REAL_DATA_DIR: "1",
  };
  if (
    path.basename(cwd) !== "workspace" ||
    path.basename(home) !== "home" ||
    path.basename(base) !== "hylla-lanetest-mentions" ||
    Object.keys(env).length !== Object.keys(expected).length ||
    Object.entries(expected).some(([key, value]) => env[key] !== value)
  )
    throw new Error("unsafe recipient environment or workspace");
  for (const target of [base, cwd, home, data]) {
    if (realpathSync(target) !== target)
      throw new Error("recipient paths must not follow symlinks");
  }
  const marker = path.join(base, ".hylla-lanetest");
  if (
    realpathSync(marker) !== marker ||
    readFileSync(marker, "utf8").trim() !== "mentions"
  )
    throw new Error("recipient test marker does not name mentions");
  if (existsSync(path.join(cwd, ".git")))
    throw new Error("recipient workspace must not be a repository");
  return { cli, cwd, env };
}

function emit(message: Record<string, unknown>): void {
  console.log(JSON.stringify(message));
}

async function main(): Promise<void> {
  const { cli, cwd, env } = recipientConfig(process.env);
  const channel = await Channel.start("realapp-peer", cli, env, cwd);
  let emitted = 0;
  const timer = setInterval(() => {
    for (; emitted < channel.events.length; emitted++)
      emit({ kind: "recipient-event", ...channel.events[emitted] });
  }, 200);
  let stopping: Promise<void> | undefined;
  let reported = false;
  function report(error: unknown): void {
    if (reported) return;
    reported = true;
    emit({
      kind: "recipient-error",
      message: error instanceof Error ? error.message : String(error),
    });
    process.exitCode = 1;
  }
  function stop(): Promise<void> {
    if (stopping) return stopping;
    clearInterval(timer);
    process.stdin.pause();
    process.stdin.removeListener("end", onEnd);
    process.removeListener("SIGTERM", onEnd);
    process.removeListener("SIGINT", onEnd);
    stopping = channel.stop().catch(report);
    return stopping;
  }
  function onEnd(): void {
    void stop();
  }
  void channel.closed.then((outcome) => {
    if (outcome.error) report(outcome.error);
    return stop();
  });
  process.on("SIGTERM", onEnd);
  process.on("SIGINT", onEnd);
  process.stdin.resume();
  process.stdin.on("end", onEnd);
  channel.assertRunning();
  emit({ kind: "recipient-ready", name: "realapp-peer", protocol: 1 });
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href
) {
  main().catch((error: unknown) => {
    emit({
      kind: "recipient-error",
      message: error instanceof Error ? error.message : String(error),
    });
    process.exitCode = 1;
  });
}
