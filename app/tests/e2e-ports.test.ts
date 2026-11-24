import {
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import {
  assertSlotsDisjoint,
  type Checkout,
  cargoTargetDir,
  claimSlot,
  classifyCheckout,
  declaredScratchRoot,
  type PortSet,
  portsFor,
  readCheckout,
  resolvePortOffset,
  SLOT_COUNT,
  sentinelFor,
  slotOffset,
} from "./e2e-ports";

const BASE: PortSet = { embeddings: 4953, devserver: 4952, vite: 1420 };

const LANE: Checkout = {
  kind: "worktree",
  toplevel: "/repo/lanes/wt-e2eports",
  lane: "e2eports",
};

const PRIMARY: Checkout = { kind: "primary", toplevel: "/repo/main" };

const neverClaim = () => {
  throw new Error("claim must not run");
};

const cleanups: Array<() => Promise<void> | void> = [];
afterEach(async () => {
  for (const cleanup of cleanups.splice(0)) await cleanup();
});

function all(ports: PortSet): number[] {
  return [ports.embeddings, ports.devserver, ports.vite];
}

describe("checkout classification", () => {
  it("an ordinary clone is primary", () => {
    expect(
      classifyCheckout({
        toplevel: "/src/hylla",
        gitDir: "/src/hylla/.git",
        commonDir: "/src/hylla/.git",
        bare: false,
      }),
    ).toEqual({ kind: "primary", toplevel: "/src/hylla" });
  });

  it("the bare layout's main/ is primary", () => {
    expect(
      classifyCheckout({
        toplevel: "/b/hylla/main",
        gitDir: "/b/hylla/worktrees/main",
        commonDir: "/b/hylla",
        bare: true,
      }),
    ).toEqual({ kind: "primary", toplevel: "/b/hylla/main" });
  });

  it("a lane is a worktree named after its job", () => {
    expect(
      classifyCheckout({
        toplevel: "/b/hylla/lanes/wt-e2eports",
        gitDir: "/b/hylla/worktrees/wt-e2eports",
        commonDir: "/b/hylla",
        bare: true,
      }),
    ).toEqual({
      kind: "worktree",
      toplevel: "/b/hylla/lanes/wt-e2eports",
      lane: "e2eports",
    });
  });

  it("an unsafe worktree name fails loud", () => {
    expect(() =>
      classifyCheckout({
        toplevel: "/b/hylla/lanes/wt-x-tauri",
        gitDir: "/b/hylla/worktrees/x",
        commonDir: "/b/hylla",
        bare: true,
      }),
    ).toThrow(/wt-x-tauri/);
  });

  it("a directory outside any checkout fails loud naming it", () => {
    const dir = mkdtempSync(join(tmpdir(), "e2e-ports-nogit-"));
    cleanups.push(() => rmSync(dir, { recursive: true, force: true }));
    expect(() => readCheckout(dir)).toThrow(dir);
  });
});

describe("offset resolution", () => {
  it("the primary checkout keeps offset 0", async () => {
    const resolved = await resolvePortOffset({}, PRIMARY, BASE, neverClaim);
    expect(resolved.offset).toBe(0);
    expect(resolved.source).toBe("primary");
  });

  it("an explicit offset wins, even in a worktree", async () => {
    const resolved = await resolvePortOffset(
      { HYLLA_E2E_PORT_OFFSET: "20" },
      LANE,
      BASE,
      neverClaim,
    );
    expect(resolved.offset).toBe(20);
    expect(resolved.source).toBe("explicit");
  });

  it("an invalid explicit offset fails loud", async () => {
    await expect(
      resolvePortOffset(
        { HYLLA_E2E_PORT_OFFSET: "abc" },
        LANE,
        BASE,
        neverClaim,
      ),
    ).rejects.toThrow(/HYLLA_E2E_PORT_OFFSET/);
  });

  it("a worktree with no explicit offset claims a slot, never 0", async () => {
    const resolved = await resolvePortOffset({}, LANE, BASE);
    cleanups.push(() => resolved.claim?.release());
    expect(resolved.source).toBe("claimed");
    expect(resolved.offset).toBeGreaterThan(0);
  });
});

describe("slot arithmetic", () => {
  it("no two slots share any port, across all three kinds and the sentinels", () => {
    const seen = new Map<number, string>();
    for (let slot = 1; slot <= SLOT_COUNT; slot += 1) {
      const ports = portsFor(slotOffset(slot), BASE);
      for (const [kind, port] of [
        ...Object.entries(ports),
        ["sentinel", sentinelFor(slot)] as const,
      ]) {
        const owner = `slot ${slot} ${kind}`;
        expect(seen.get(port), `${owner} reuses ${port}`).toBeUndefined();
        seen.set(port, owner);
      }
    }
    for (const port of all(BASE)) expect(seen.has(port)).toBe(false);
  });

  it("sentinels sit outside every port any explicit offset can reach", () => {
    for (let offset = 0; offset <= 500; offset += 1) {
      for (const port of all(portsFor(offset, BASE))) {
        for (let slot = 1; slot <= SLOT_COUNT; slot += 1) {
          expect(port).not.toBe(sentinelFor(slot));
        }
      }
    }
  });

  it("a base whose ports overlap across slots fails loud", () => {
    expect(() =>
      assertSlotsDisjoint({ embeddings: 4962, devserver: 4952, vite: 1420 }),
    ).toThrow(/4962/);
    expect(() => assertSlotsDisjoint(BASE)).not.toThrow();
  });
});

describe("claiming", () => {
  it("two concurrent claims get disjoint port sets", async () => {
    const [a, b] = await Promise.all([claimSlot(BASE), claimSlot(BASE)]);
    cleanups.push(
      () => a.release(),
      () => b.release(),
    );
    expect(a.offset).not.toBe(b.offset);
    const overlap = all(a.ports).filter((port) => all(b.ports).includes(port));
    expect(overlap).toEqual([]);
  });

  it("a slot stays held until released", async () => {
    const first = await claimSlot(BASE);
    const second = await claimSlot(BASE);
    cleanups.push(() => second.release());
    expect(second.offset).not.toBe(first.offset);
    await first.release();
    const third = await claimSlot(BASE);
    cleanups.push(() => third.release());
    expect(third.offset).toBe(first.offset);
  });

  it("a slot whose service port is already bound is skipped", async () => {
    const probe = await claimSlot(BASE);
    const target = probe.ports.devserver;
    await probe.release();
    const squatter = net.createServer();
    await new Promise<void>((resolve) =>
      squatter.listen(target, "127.0.0.1", resolve),
    );
    cleanups.push(
      () => new Promise<void>((resolve) => squatter.close(() => resolve())),
    );
    const claimed = await claimSlot(BASE);
    cleanups.push(() => claimed.release());
    expect(all(claimed.ports)).not.toContain(target);
  });

  it("no free slot fails loud naming what was busy", async () => {
    await expect(
      claimSlot(BASE, {
        hold: async () => null,
        busyReason: async () => null,
      }),
    ).rejects.toThrow(/no free e2e port slot[\s\S]*sentinel/);
    await expect(
      claimSlot(BASE, {
        hold: async () => ({ release: async () => {} }),
        busyReason: async () => "bound",
      }),
    ).rejects.toThrow(/HYLLA_E2E_PORT_OFFSET/);
  });
});

describe("cargo target dir, with a scratch root declared", () => {
  it("accepts the configured gate target only under the marked scratch root", () => {
    const fixture = mkdtempSync(join(tmpdir(), "gate-target-"));
    cleanups.push(() => rmSync(fixture, { recursive: true, force: true }));
    const root = join(realpathSync(fixture), "scratch");
    mkdirSync(root);
    writeFileSync(join(root, ".hylla-scratch-root"), root);
    const select = (target: string) => {
      const env = { CASCADE_SCRATCH_ROOT: root, CARGO_TARGET_DIR: target };
      return cargoTargetDir(LANE, env, () => declaredScratchRoot(env));
    };
    const inside = join(root, "configured");
    expect(select(inside)).toBe(inside);
    expect(() => select(join(`${root}-other`, "configured"))).toThrow(
      /is not inside the declared scratch root/,
    );
  });

  const root = () => "/Volumes/Scratch";
  const DECLARED = { CASCADE_SCRATCH_ROOT: "/Volumes/Scratch" };

  it("an explicit CARGO_TARGET_DIR inside the scratch root is used as is", () => {
    expect(
      cargoTargetDir(
        LANE,
        {
          ...DECLARED,
          CARGO_TARGET_DIR: "/Volumes/Scratch/mine",
          GATE_TARGET: "/x",
        },
        root,
      ),
    ).toBe("/Volumes/Scratch/mine");
  });

  it("an explicit CARGO_TARGET_DIR outside the scratch root is refused", () => {
    expect(() =>
      cargoTargetDir(
        PRIMARY,
        { ...DECLARED, CARGO_TARGET_DIR: "/repo/main/target" },
        root,
      ),
    ).toThrow(
      /CARGO_TARGET_DIR=\/repo\/main\/target is not inside .*\/Volumes\/Scratch/,
    );
  });

  it("a relative or escaping target dir is refused", () => {
    expect(() =>
      cargoTargetDir(
        PRIMARY,
        { ...DECLARED, CARGO_TARGET_DIR: "target" },
        root,
      ),
    ).toThrow(/not inside/);
    expect(() =>
      cargoTargetDir(
        PRIMARY,
        { ...DECLARED, CARGO_TARGET_DIR: "/Volumes/Scratch/../elsewhere" },
        root,
      ),
    ).toThrow(/not inside/);
    expect(() =>
      cargoTargetDir(
        PRIMARY,
        { ...DECLARED, CARGO_TARGET_DIR: "/Volumes/Scratch" },
        root,
      ),
    ).toThrow(/not inside/);
  });

  it("the primary checkout builds in the standing gate dir, never cargo's default", () => {
    expect(cargoTargetDir(PRIMARY, DECLARED, root)).toBe(
      "/Volumes/Scratch/hylla-gate",
    );
  });

  it("the primary checkout uses the gate's exported GATE_TARGET", () => {
    expect(
      cargoTargetDir(
        PRIMARY,
        { ...DECLARED, GATE_TARGET: "/Volumes/Scratch/hylla-gate-lane-x" },
        root,
      ),
    ).toBe("/Volumes/Scratch/hylla-gate-lane-x");
  });

  it("a GATE_TARGET outside the scratch root is refused", () => {
    expect(() =>
      cargoTargetDir(
        PRIMARY,
        { ...DECLARED, GATE_TARGET: "/repo/main/target" },
        root,
      ),
    ).toThrow(/GATE_TARGET=\/repo\/main\/target is not inside/);
  });

  it("a lane builds into its own dir under the scratch root", () => {
    expect(cargoTargetDir(LANE, DECLARED, root)).toBe(
      "/Volumes/Scratch/hylla-gate-lane-e2eports",
    );
  });

  it("a declared root that does not resolve fails loud, on every checkout", () => {
    const broken = () => {
      throw new Error("CASCADE_SCRATCH_ROOT=/Volumes/Gone: no marker");
    };
    for (const checkout of [LANE, PRIMARY]) {
      expect(() => cargoTargetDir(checkout, DECLARED, broken)).toThrow(
        /CASCADE_SCRATCH_ROOT/,
      );
      expect(() =>
        cargoTargetDir(
          checkout,
          { ...DECLARED, CARGO_TARGET_DIR: "/Volumes/Scratch/x" },
          broken,
        ),
      ).toThrow(/CASCADE_SCRATCH_ROOT/);
    }
  });
});

describe("cargo target dir, with no scratch root declared", () => {
  // A contributor's own machine: nothing is asked of it, so the run builds
  // where cargo always would, and the scratch tool is never asked.
  const never = () => {
    throw new Error("the scratch root was asked for, with none declared");
  };

  it("leaves cargo at its own default on every checkout", () => {
    for (const checkout of [LANE, PRIMARY]) {
      expect(cargoTargetDir(checkout, {}, never)).toBeUndefined();
      expect(
        cargoTargetDir(checkout, { CASCADE_SCRATCH_ROOT: "  " }, never),
      ).toBeUndefined();
    }
  });

  it("uses the contributor's own CARGO_TARGET_DIR as is", () => {
    expect(
      cargoTargetDir(PRIMARY, { CARGO_TARGET_DIR: "/repo/main/target" }, never),
    ).toBe("/repo/main/target");
  });

  it("uses the gate's exported GATE_TARGET as is on the primary checkout", () => {
    expect(
      cargoTargetDir(PRIMARY, { GATE_TARGET: "/builds/gate" }, never),
    ).toBe("/builds/gate");
  });
});
