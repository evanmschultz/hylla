/**
 * The cargo binaries an e2e run starts, built once and run from a copy only
 * this run knows about.
 *
 * On macOS cargo re-creates a binary's uplifted path (`target/debug/<name>`) on
 * EVERY build, a no-op one included, by removing the file and copying it back.
 * So any cargo build of the same package during the run — a worker's, a
 * seeder's `cargo run`, the developer's — leaves a moment where that path does
 * not exist, and a spawn landing in it fails with ENOENT. No build writes to the
 * copy, so no build can race a spawn of it.
 */
import { execFileSync } from "node:child_process";
import {
  accessSync,
  chmodSync,
  constants,
  copyFileSync,
  existsSync,
  mkdirSync,
  statSync,
} from "node:fs";
import path from "node:path";

export interface CargoBinary {
  /** The variable the pinned copy's absolute path is exported in. */
  readonly envVar: string;
  /** Cargo's target name, which is also the copy's file name. */
  readonly name: string;
  /** Cargo's target kind: `bin` or `example`. */
  readonly kind: "bin" | "example";
  readonly buildArgs: readonly string[];
}

export const DEVSERVER: CargoBinary = {
  envVar: "HYLLA_E2E_DEVSERVER_BIN",
  name: "devserver",
  kind: "bin",
  buildArgs: [
    "build",
    "-p",
    "hylla-fe-api",
    "--features",
    "devserver",
    "--bin",
    "devserver",
  ],
};

export const KANBAN_DEMO: CargoBinary = {
  envVar: "HYLLA_E2E_KANBAN_DEMO_BIN",
  name: "kanban_demo",
  kind: "example",
  buildArgs: ["build", "-p", "hylla-workflow", "--example", "kanban_demo"],
};

/**
 * The product's own CLI: a spec that needs the board changed by someone other
 * than the page under test does it the way an orchestrator does, through
 * `hylla serve`.
 */
export const HYLLA_CLI: CargoBinary = {
  envVar: "HYLLA_E2E_HYLLA_BIN",
  name: "hylla",
  kind: "bin",
  buildArgs: ["build", "-p", "hylla-cli", "--bin", "hylla"],
};

/**
 * Each binary builds in its own cargo call. Cargo unifies features over every
 * package one call names, so a joint call builds each program with other
 * features than it gets alone: the example pulls in every named package's
 * dev-dependencies (hylla-cli's turns on `hylla-ingest/test-doubles`), and
 * `devserver` turns on hyper's `server` in the closure of `hylla`. Re-check
 * any merge with `cargo tree -e normal,build --format '{p}|{f}'` per call.
 */
export const PINNED_BINARIES: readonly CargoBinary[] = [
  DEVSERVER,
  KANBAN_DEMO,
  HYLLA_CLI,
];

/**
 * Cargo's JSON messages for a build of every dependency run to about a
 * megabyte; the bound is far above that and still stops a runaway child.
 */
const CARGO_JSON_LIMIT_BYTES = 64 * 1024 * 1024;

/**
 * The executable cargo reported for one target, read from its
 * `compiler-artifact` messages. Exactly one, or it throws: guessing between
 * two would pin the wrong binary silently.
 */
export function artifactExecutable(
  stdout: string,
  binary: Pick<CargoBinary, "name" | "kind">,
): string {
  const found: string[] = [];
  for (const line of stdout.split("\n")) {
    // Cargo's docs: only a line starting with `{` is one of its messages.
    if (!line.startsWith("{")) continue;
    const message = JSON.parse(line) as {
      reason?: string;
      target?: { name?: string; kind?: string[] };
      executable?: string | null;
    };
    if (
      message.reason === "compiler-artifact" &&
      message.target?.name === binary.name &&
      message.target.kind?.includes(binary.kind) === true &&
      typeof message.executable === "string"
    ) {
      found.push(message.executable);
    }
  }
  if (found.length !== 1) {
    throw new Error(
      `cargo reported ${found.length} executable(s) for ${binary.kind} ${binary.name}, expected exactly 1` +
        (found.length > 0 ? `: ${found.join(", ")}` : ""),
    );
  }
  return found[0];
}

/**
 * Copies a built binary into `dir` and returns the copy's path. A clone where
 * the filesystem supports one (APFS), a plain copy where it does not.
 */
export function pinCopy(source: string, dir: string, name: string): string {
  mkdirSync(dir, { recursive: true });
  const pinned = path.join(dir, name);
  copyFileSync(source, pinned, constants.COPYFILE_FICLONE);
  chmodSync(pinned, 0o755);
  return pinned;
}

/**
 * Builds one binary and pins a copy of it in `dir`. Cargo's human output goes
 * to the terminal as it would for a plain build; only the JSON on stdout is
 * read.
 */
export function buildAndPin(
  binary: CargoBinary,
  dir: string,
  cwd: string,
  timeoutMs: number,
): string {
  const stdout = execFileSync(
    "cargo",
    [...binary.buildArgs, "--message-format=json-render-diagnostics"],
    {
      cwd,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "inherit"],
      timeout: timeoutMs,
      maxBuffer: CARGO_JSON_LIMIT_BYTES,
    },
  );
  return pinCopy(artifactExecutable(stdout, binary), dir, binary.name);
}

/**
 * A dir holding every binary of {@link PINNED_BINARIES}, built from the base
 * commit, for a run whose change touched no Rust: the binaries are pinned from
 * it and cargo never runs. The caller must verify that the checkout differs
 * from that base in front-end paths alone before declaring this directory. A
 * checkout holding {@link NEVER_COMPILE_MARKER} needs it for every real run.
 */
export const PREBUILT_DIR_VAR = "HYLLA_E2E_PREBUILT_DIR";

/**
 * An untracked file at a checkout's top level, made by hand, that says the
 * checkout never compiles for an e2e run. With it, a run that names no
 * {@link PREBUILT_DIR_VAR} refuses before any cargo call instead of building.
 */
export const NEVER_COMPILE_MARKER = ".hylla/e2e-never-compile";

/** Whether `toplevel` holds {@link NEVER_COMPILE_MARKER}. */
export function neverCompiles(toplevel: string): boolean {
  return existsSync(path.join(toplevel, NEVER_COMPILE_MARKER));
}

/**
 * Whether Playwright was asked only to list tests. A listing starts no server
 * and runs no global set-up, so it needs no binary.
 */
export function isListing(argv: readonly string[]): boolean {
  return argv.includes("--list");
}

/** What the config does about the cargo binaries before a run. */
export type PrebuildPlan =
  | { readonly kind: "none" }
  | { readonly kind: "pin"; readonly prebuiltDir: string }
  | { readonly kind: "refuse"; readonly message: string }
  | { readonly kind: "build" };

/**
 * A listing needs no binary. A named folder is pinned from. A never-compile
 * checkout with no folder refuses. Otherwise every binary is built.
 */
export function prebuildPlan(input: {
  readonly listing: boolean;
  readonly prebuiltDir: string | undefined;
  readonly neverCompiles: boolean;
}): PrebuildPlan {
  if (input.listing) return { kind: "none" };
  if (input.prebuiltDir !== undefined && input.prebuiltDir !== "") {
    return { kind: "pin", prebuiltDir: input.prebuiltDir };
  }
  if (input.neverCompiles) {
    const names = PINNED_BINARIES.map((binary) => binary.name);
    const list = `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
    return {
      kind: "refuse",
      message:
        `[hylla-e2e] this checkout never compiles (${NEVER_COMPILE_MARKER}): ` +
        `set ${PREBUILT_DIR_VAR} to a folder holding ${list}.`,
    };
  }
  return { kind: "build" };
}

/**
 * Pins `binary` from `prebuiltDir` in `dir`, refusing a dir that lacks it:
 * falling back to a build would hide that the run was handed the wrong dir.
 */
export function pinPrebuilt(
  binary: CargoBinary,
  prebuiltDir: string,
  dir: string,
): string {
  const source = path.join(prebuiltDir, binary.name);
  const named = { [binary.envVar]: source };
  try {
    pinnedBinary(binary, named);
  } catch (cause) {
    throw new Error(
      `${PREBUILT_DIR_VAR}=${prebuiltDir}: ${source} does not exist or is not an executable file`,
      { cause },
    );
  }
  return pinCopy(source, dir, binary.name);
}

/**
 * The pinned copy's path. Throws naming the variable when it is unset or does
 * not name an executable file, because falling back to cargo's own path would
 * bring the race back.
 */
export function pinnedBinary(
  binary: CargoBinary,
  env: NodeJS.ProcessEnv = process.env,
): string {
  const value = env[binary.envVar];
  const fix =
    "playwright.config.ts builds and exports it before any worker starts; run the suite through it";
  if (value === undefined || value === "") {
    throw new Error(`${binary.envVar} is unset. ${fix}.`);
  }
  let isFile: boolean;
  try {
    isFile = statSync(value).isFile();
  } catch (cause) {
    throw new Error(`${binary.envVar}=${value} does not exist. ${fix}.`, {
      cause,
    });
  }
  if (!isFile) {
    throw new Error(`${binary.envVar}=${value} is not a regular file.`);
  }
  try {
    accessSync(value, constants.X_OK);
  } catch (cause) {
    throw new Error(`${binary.envVar}=${value} is not executable.`, { cause });
  }
  return value;
}
