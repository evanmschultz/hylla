/**
 * Which ports and which cargo target dir this e2e run uses, so several
 * worktrees can run the tier at once with nothing set by hand.
 *
 * Ports come from a CLAIMED slot, not a hash of the path: a hash mod N has
 * birthday collisions long before N worktrees exist, and a collision here is a
 * run binding its frontend against another lane's backend. A slot is claimed by
 * binding its sentinel port, so the kernel is the lock — it cannot be taken
 * twice, and it is released when the runner dies, SIGKILL included, leaving no
 * stale lock file behind. The sentinel is held for the whole run because the
 * devserver port itself stays unbound for minutes while cargo builds.
 */
import { execFileSync } from "node:child_process";
import { lstatSync, readFileSync, realpathSync, statSync } from "node:fs";
import net from "node:net";
import path from "node:path";

export interface PortSet {
  embeddings: number;
  devserver: number;
  vite: number;
}

export type Checkout =
  | { kind: "primary"; toplevel: string }
  | { kind: "worktree"; toplevel: string; lane: string };

/**
 * Offsets step by this much, so every port of one slot differs from every port
 * of another by at least 10 while the pinned bases differ by 1 (devserver and
 * embeddings) — two slots can never land on each other's ports.
 */
export const SLOT_STRIDE = 10;

/** `HYLLA_E2E_PORT_OFFSET`'s ceiling; 50 slots reach it exactly. */
export const MAX_OFFSET = 500;

export const SLOT_COUNT = MAX_OFFSET / SLOT_STRIDE;

/**
 * Above the highest port any offset in 0..=500 can reach (5453), so a held
 * sentinel never blocks a run that chose its offset by hand.
 */
const SENTINEL_BASE = 5460;

/** The lane-name rule build dirs follow; a `-tauri` suffix would alias another lane's dir. */
const LANE_NAME = /^[A-Za-z0-9][A-Za-z0-9._-]{0,80}$/;

const LANE_DIR_PREFIX = "wt-";

export function slotOffset(slot: number): number {
  return slot * SLOT_STRIDE;
}

export function sentinelFor(slot: number): number {
  return SENTINEL_BASE + slot;
}

export function portsFor(offset: number, base: PortSet): PortSet {
  return {
    embeddings: base.embeddings + offset,
    devserver: base.devserver + offset,
    vite: base.vite + offset,
  };
}

/**
 * Throws when the declared base ports let two slots share a port. The base
 * comes partly from a declaration file, so the stride's guarantee is checked
 * against the real numbers every run rather than assumed.
 */
export function assertSlotsDisjoint(base: PortSet): void {
  const owner = new Map<number, string>();
  for (let slot = 0; slot <= SLOT_COUNT; slot += 1) {
    const ports: Array<[string, number]> = Object.entries(
      portsFor(slotOffset(slot), base),
    );
    if (slot > 0) ports.push(["sentinel", sentinelFor(slot)]);
    for (const [kind, port] of ports) {
      const here = `slot ${slot} ${kind}`;
      const previous = owner.get(port);
      if (previous !== undefined) {
        throw new Error(
          `e2e port slots overlap: port ${port} is both ${previous} and ${here}. ` +
            `Base ports ${JSON.stringify(base)} are too close for a stride of ${SLOT_STRIDE}.`,
        );
      }
      owner.set(port, here);
    }
  }
}

export function classifyCheckout(git: {
  toplevel: string;
  gitDir: string;
  commonDir: string;
  bare: boolean;
}): Checkout {
  // An ordinary clone (CI), or `main/` beside a bare repo (HYLLA.md §12).
  const primary =
    git.gitDir === git.commonDir ||
    (git.bare && git.toplevel === path.join(git.commonDir, "main"));
  if (primary) return { kind: "primary", toplevel: git.toplevel };
  const dir = path.basename(git.toplevel);
  const lane = dir.startsWith(LANE_DIR_PREFIX)
    ? dir.slice(LANE_DIR_PREFIX.length)
    : dir;
  if (!LANE_NAME.test(lane) || lane.endsWith("-tauri")) {
    throw new Error(
      `worktree ${git.toplevel}: "${dir}" is not a safe lane name for a cargo target dir. ` +
        `Rename the worktree, or set CARGO_TARGET_DIR and HYLLA_E2E_PORT_OFFSET yourself.`,
    );
  }
  return { kind: "worktree", toplevel: git.toplevel, lane };
}

function git(cwd: string, args: string[]): string {
  try {
    return execFileSync("git", ["-C", cwd, ...args], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    }).trim();
  } catch (cause) {
    const stderr = (cause as { stderr?: string }).stderr?.trim() ?? "";
    throw new Error(
      `cannot tell which checkout ${cwd} is (git ${args.join(" ")} failed: ${stderr}). ` +
        `Set HYLLA_E2E_PORT_OFFSET and CARGO_TARGET_DIR yourself.`,
      { cause },
    );
  }
}

export function readCheckout(cwd: string): Checkout {
  const [toplevel, gitDir, commonDir] = git(cwd, [
    "rev-parse",
    "--path-format=absolute",
    "--show-toplevel",
    "--absolute-git-dir",
    "--git-common-dir",
  ]).split("\n");
  if (!toplevel || !gitDir || !commonDir) {
    throw new Error(`git rev-parse in ${cwd} returned fewer than three paths`);
  }
  return classifyCheckout({
    toplevel: realpathSync(toplevel),
    gitDir: realpathSync(gitDir),
    commonDir: realpathSync(commonDir),
    bare: git(cwd, ["config", "--bool", "core.bare"]) === "true",
  });
}

export interface Hold {
  release(): Promise<void>;
}

export interface SlotProbe {
  /** Binds the sentinel; null when another run already holds it. */
  hold(port: number): Promise<Hold | null>;
  /** Why the port is unusable, or null when it is free. */
  busyReason(port: number): Promise<string | null>;
}

export interface Claim {
  offset: number;
  ports: PortSet;
  sentinel: number;
  release(): Promise<void>;
}

function holdSentinel(port: number): Promise<Hold | null> {
  return new Promise((resolve, reject) => {
    const server = net.createServer((socket) => socket.destroy());
    server.once("error", (error: NodeJS.ErrnoException) => {
      if (error.code === "EADDRINUSE") resolve(null);
      else
        reject(
          new Error(`cannot bind e2e slot sentinel ${port}`, { cause: error }),
        );
    });
    server.listen({ port, host: "127.0.0.1", exclusive: true }, () => {
      // Must not keep the runner alive: the hold ends when the run does.
      server.unref();
      resolve({
        release: () => new Promise<void>((done) => server.close(() => done())),
      });
    });
  });
}

/** Refused, or no loopback address of that family: nothing listens there. */
const NOTHING_LISTENING = new Set([
  "ECONNREFUSED",
  "EADDRNOTAVAIL",
  "ENETUNREACH",
  "EAFNOSUPPORT",
]);

function connectReason(host: string, port: number): Promise<string | null> {
  return new Promise((resolve) => {
    const socket = net.connect({ host, port });
    socket.setTimeout(1_000);
    socket.once("connect", () => {
      socket.destroy();
      resolve(`something answers on ${host}:${port}`);
    });
    socket.once("timeout", () => {
      socket.destroy();
      resolve(`${host}:${port} neither accepted nor refused within 1s`);
    });
    socket.once("error", (error: NodeJS.ErrnoException) => {
      resolve(
        error.code !== undefined && NOTHING_LISTENING.has(error.code)
          ? null
          : `${host}:${port} probe failed: ${error.code ?? error.message}`,
      );
    });
  });
}

function bindReason(port: number): Promise<string | null> {
  return new Promise((resolve) => {
    const server = net.createServer();
    server.once("error", (error: NodeJS.ErrnoException) =>
      resolve(`cannot bind 127.0.0.1:${port}: ${error.code ?? error.message}`),
    );
    server.listen({ port, host: "127.0.0.1", exclusive: true }, () =>
      server.close(() => resolve(null)),
    );
  });
}

/**
 * Connect AND bind: Vite binds `localhost`, which may be ::1, and a wildcard
 * listener does not always stop a specific-address bind on macOS — either
 * probe alone can call a taken port free.
 */
async function portBusyReason(port: number): Promise<string | null> {
  for (const probe of [
    () => connectReason("127.0.0.1", port),
    () => connectReason("::1", port),
    () => bindReason(port),
  ]) {
    const reason = await probe();
    if (reason !== null) return reason;
  }
  return null;
}

const LIVE_PROBE: SlotProbe = {
  hold: holdSentinel,
  busyReason: portBusyReason,
};

/**
 * The lowest slot whose sentinel this run can hold and whose three ports are
 * free. A port bound by a run that chose its offset by hand makes the slot
 * skip; a hand-chosen run starting after the claim still meets Playwright's
 * own busy-port refusal, so the two never silently share a server.
 */
export async function claimSlot(
  base: PortSet,
  probe: SlotProbe = LIVE_PROBE,
): Promise<Claim> {
  const skipped: string[] = [];
  for (let slot = 1; slot <= SLOT_COUNT; slot += 1) {
    const sentinel = sentinelFor(slot);
    const hold = await probe.hold(sentinel);
    if (hold === null) {
      skipped.push(`slot ${slot}: sentinel ${sentinel} held by another run`);
      continue;
    }
    const offset = slotOffset(slot);
    const ports = portsFor(offset, base);
    const reasons: string[] = [];
    for (const port of Object.values(ports)) {
      const reason = await probe.busyReason(port);
      if (reason !== null) reasons.push(reason);
    }
    if (reasons.length === 0) {
      return { offset, ports, sentinel, release: () => hold.release() };
    }
    await hold.release();
    skipped.push(`slot ${slot}: ${reasons.join("; ")}`);
  }
  throw new Error(
    `no free e2e port slot among ${SLOT_COUNT}:\n  ${skipped.join("\n  ")}\n` +
      `Stop a run, or set HYLLA_E2E_PORT_OFFSET to a free offset yourself.`,
  );
}

export function parseOffset(raw: string | undefined): number | undefined {
  if (raw === undefined) return undefined;
  const offset = Number(raw);
  if (
    raw.trim() === "" ||
    !Number.isInteger(offset) ||
    offset < 0 ||
    offset > MAX_OFFSET
  ) {
    throw new Error(
      `HYLLA_E2E_PORT_OFFSET must be an integer in 0..=${MAX_OFFSET}, got ${JSON.stringify(raw)}`,
    );
  }
  return offset;
}

export interface ResolvedOffset {
  offset: number;
  source: "explicit" | "primary" | "claimed";
  claim?: Claim;
}

export async function resolvePortOffset(
  env: Record<string, string | undefined>,
  checkout: Checkout,
  base: PortSet,
  claim: (base: PortSet) => Promise<Claim> = claimSlot,
): Promise<ResolvedOffset> {
  const explicit = parseOffset(env.HYLLA_E2E_PORT_OFFSET);
  if (explicit !== undefined) return { offset: explicit, source: "explicit" };
  if (checkout.kind === "primary") return { offset: 0, source: "primary" };
  const claimed = await claim(base);
  return { offset: claimed.offset, source: "claimed", claim: claimed };
}

/** The standing gate dir the push gate builds in (`docs/constitution/gate.md`). */
const STANDING_GATE_DIR = "hylla-gate";

function insideRoot(variable: string, dir: string, root: string): string {
  const rel = path.relative(root, path.resolve(dir));
  if (
    !path.isAbsolute(dir) ||
    rel === "" ||
    rel.startsWith("..") ||
    path.isAbsolute(rel)
  ) {
    throw new Error(
      `${variable}=${dir} is not inside the declared scratch root ${root}. ` +
        `Every cargo build lands under it (HYLLA.md §2); point ${variable} at a dir inside it.`,
    );
  }
  return dir;
}

/** The variable a machine declares its build scratch root in. */
const SCRATCH_ROOT_VAR = "CASCADE_SCRATCH_ROOT";

/**
 * The target dir every cargo child of this run builds into.
 *
 * Where a machine declares a scratch root, ALWAYS under it: cargo's own
 * default is `<checkout>/target`, outside every sweep's reach there. A
 * worktree gets its own dir, since sharing the primary's blocks on its build
 * lock for a whole cold build; the primary uses the gate's standing dir. A
 * declared root that does not resolve fails loud.
 *
 * Where none is declared, the machine is a contributor's own to manage: the
 * run builds where cargo would, or where they pointed it.
 *
 * The global package-cache lock is NOT removed by this and is why the config
 * prebuilds before any server waits.
 *
 * @returns `undefined` when cargo's own default stands
 */
export function cargoTargetDir(
  checkout: Checkout,
  env: Record<string, string | undefined>,
  scratchRoot: () => string,
): string | undefined {
  const explicit = (env.CARGO_TARGET_DIR ?? "").trim();
  const gate = (env.GATE_TARGET ?? "").trim();
  if ((env[SCRATCH_ROOT_VAR] ?? "").trim() === "") {
    if (explicit !== "") return explicit;
    if (checkout.kind === "primary" && gate !== "") return gate;
    return undefined;
  }
  const root = scratchRoot();
  if (explicit !== "") return insideRoot("CARGO_TARGET_DIR", explicit, root);
  if (checkout.kind === "worktree") {
    return path.join(root, `hylla-gate-lane-${checkout.lane}`);
  }
  if (gate !== "") return insideRoot("GATE_TARGET", gate, root);
  return path.join(root, STANDING_GATE_DIR);
}

/**
 * The declared, marker-verified scratch root: the same rule the cargo guard
 * applies. The value is absolute, resolves to a dir other than `/`, and holds a
 * regular (non-symlink) `.hylla-scratch-root` marker naming its real path; a
 * moved or copied marker marks nothing.
 */
export function declaredScratchRoot(
  env: Record<string, string | undefined>,
): string {
  const raw = (env[SCRATCH_ROOT_VAR] ?? "").trim();
  const refuse = (why: string): never => {
    throw new Error(
      `${SCRATCH_ROOT_VAR} is declared, so the e2e run's cargo builds must land under it, but ${why}.\n` +
        `Fix the declared root, or unset ${SCRATCH_ROOT_VAR} to build where cargo would.`,
    );
  };
  if (raw === "") refuse(`${SCRATCH_ROOT_VAR} is empty`);
  if (!path.isAbsolute(raw))
    refuse(`${SCRATCH_ROOT_VAR}=${raw} is not absolute`);
  let real = "";
  try {
    real = realpathSync(raw);
  } catch {
    refuse(`${SCRATCH_ROOT_VAR}=${raw} does not resolve`);
  }
  if (real === path.sep) refuse(`${SCRATCH_ROOT_VAR}=${raw} resolves to /`);
  if (!statSync(real).isDirectory()) refuse(`${real} is not a directory`);
  const marker = path.join(real, ".hylla-scratch-root");
  let isFile = false;
  try {
    isFile = lstatSync(marker).isFile();
  } catch {
    isFile = false;
  }
  if (!isFile) refuse(`${marker} is not a regular marker file`);
  const recorded = readFileSync(marker, "utf8").trim();
  if (recorded !== real) refuse(`${marker} names ${recorded}, not ${real}`);
  return real;
}
