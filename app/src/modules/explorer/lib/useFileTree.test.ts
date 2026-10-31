import type { WorkspaceEnv } from "@/modules/workspace";
import { describe, expect, it } from "vitest";
import {
  ExplorerFsListenerAuthority,
  ExplorerReadAuthority,
  ExplorerReadRequirementAuthority,
  ExplorerWatchAuthority,
  type ExplorerWatchSession,
  explorerChangedDirectories,
  isExplorerRequestCurrent,
  runExplorerReadBarrier,
} from "./useFileTree";
import { isUnderRoot } from "./watch";

function deferred<T>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe("Explorer rooted at the filesystem root", () => {
  it("explorer_root_slash_children_are_under_the_root", () => {
    expect(isUnderRoot("/Users", "/")).toBe(true);
    expect(isUnderRoot("/private/tmp", "/")).toBe(true);
    expect(isUnderRoot("/", "/")).toBe(true);
    expect(isUnderRoot("/rootx", "/root")).toBe(false);
    expect(isUnderRoot("/root/a", "/root")).toBe(true);
  });

  it("explorer_root_slash_watches_its_expanded_folders", async () => {
    const reconciled: string[][] = [];
    const authority = new ExplorerWatchAuthority(() => ({
      async reconcile(paths) {
        reconciled.push([...paths]);
      },
      async close() {},
    }));
    await authority.update("/", new Set(["/private", "/Users"]), {
      kind: "local",
    });
    expect(reconciled).toEqual([["/", "/private", "/Users"]]);
  });
});

describe("Explorer watch consumer authority", () => {
  it("acknowledges the initial root and expansions before dependent reads", async () => {
    const events: string[] = [];
    const authority = new ExplorerWatchAuthority((workspace) => {
      events.push(
        `create:${workspace.kind === "wsl" ? workspace.distro : "local"}`,
      );
      return {
        async reconcile(paths) {
          events.push(`reconcile:${[...paths].join(",")}`);
        },
        async close() {
          events.push("close");
        },
      };
    });

    await authority.update("/root", new Set(["/root/child", "/outside"]), {
      kind: "local",
    });
    events.push("read:/root");
    await authority.update("/root", new Set(["/root/child", "/root/second"]), {
      kind: "local",
    });

    expect(events).toEqual([
      "create:local",
      "reconcile:/root,/root/child",
      "read:/root",
      "reconcile:/root,/root/child,/root/second",
    ]);
  });

  it("closes the old scope and reconciles only the latest root snapshot", async () => {
    const oldClose = deferred<void>();
    const events: string[] = [];
    let sessionIndex = 0;
    const authority = new ExplorerWatchAuthority((workspace) => {
      sessionIndex += 1;
      const index = sessionIndex;
      events.push(
        `create:${index}:${
          workspace.kind === "wsl" ? workspace.distro : "local"
        }`,
      );
      let closePromise: Promise<void> | null = null;
      return {
        async reconcile(paths) {
          events.push(`reconcile:${index}:${[...paths].join(",")}`);
        },
        close() {
          if (!closePromise) {
            events.push(`close:${index}`);
            closePromise = index === 1 ? oldClose.promise : Promise.resolve();
          }
          return closePromise;
        },
      };
    });

    await authority.update("/old", new Set(), { kind: "local" });
    const stale = authority.update("/new", new Set(["/new/stale"]), {
      kind: "local",
    });
    const latest = authority.update("/new", new Set(["/new/latest"]), {
      kind: "local",
    });
    expect(events).toEqual(["create:1:local", "reconcile:1:/old", "close:1"]);
    oldClose.resolve();
    await Promise.all([stale, latest]);

    expect(events).toEqual([
      "create:1:local",
      "reconcile:1:/old",
      "close:1",
      "create:2:local",
      "reconcile:2:/new,/new/latest",
    ]);
  });

  it("rotates on workspace change using an immutable workspace snapshot", async () => {
    const events: string[] = [];
    const authority = new ExplorerWatchAuthority((workspace) => {
      events.push(
        `create:${workspace.kind === "wsl" ? workspace.distro : "local"}`,
      );
      return {
        async reconcile(paths) {
          events.push(`reconcile:${[...paths].join(",")}`);
        },
        async close() {
          events.push("close");
        },
      };
    });

    await authority.update("/root", new Set(), { kind: "local" });
    const workspace: WorkspaceEnv = { kind: "wsl", distro: "Ubuntu" };
    const rotated = authority.update("/root", new Set(), workspace);
    workspace.distro = "Mutated";
    await rotated;

    expect(events).toEqual([
      "create:local",
      "reconcile:/root",
      "close",
      "create:Ubuntu",
      "reconcile:/root",
    ]);
  });

  it("closes on cleanup and creates a fresh session for Strict replay", async () => {
    const firstClose = deferred<void>();
    const events: string[] = [];
    let nextSession = 0;
    const authority = new ExplorerWatchAuthority(() => {
      nextSession += 1;
      const session = nextSession;
      events.push(`create:${session}`);
      return {
        async reconcile(paths) {
          events.push(`reconcile:${session}:${[...paths].join(",")}`);
        },
        close() {
          events.push(`close:${session}`);
          if (session === 1) return firstClose.promise;
          return Promise.resolve();
        },
      };
    });

    await authority.update("/root", new Set(), { kind: "local" });
    const cleanup = authority.close();
    const replay = authority.update("/root", new Set(), { kind: "local" });
    firstClose.resolve();
    await Promise.all([cleanup, replay]);

    expect(events).toEqual([
      "create:1",
      "reconcile:1:/root",
      "close:1",
      "create:2",
      "reconcile:2:/root",
    ]);
  });

  it("rejects terminal session failures instead of converging unwatched", async () => {
    const failure = new Error("watch terminal");
    const session: ExplorerWatchSession = {
      reconcile: () => Promise.reject(failure),
      close: () => Promise.reject(failure),
    };
    const authority = new ExplorerWatchAuthority(() => session);

    await expect(
      authority.update("/root", new Set(), { kind: "local" }),
    ).rejects.toBe(failure);
    await expect(authority.close()).rejects.toBe(failure);
  });
});

describe("Explorer filesystem event barrier", () => {
  it("holds refresh and create reads behind listener readiness", async () => {
    const listenAck = deferred<() => void>();
    const events: string[] = [];
    const listener = new ExplorerFsListenerAuthority(async () => {
      events.push("listen");
      return listenAck.promise;
    });
    const watch = new ExplorerWatchAuthority(() => {
      events.push("create");
      return {
        async reconcile() {
          events.push("acquire");
        },
        async close() {
          events.push("close");
        },
      };
    });
    const handle = listener.open(() => undefined);
    const reads = new ExplorerReadAuthority<string>();
    const queueRead = () =>
      reads.request("/root", 1, () =>
        runExplorerReadBarrier({
          listener: handle,
          isCurrent: handle.isCurrent,
          reconcile: () => watch.update("/root", new Set(), { kind: "local" }),
          read: async () => {
            events.push("read");
          },
        }),
      );
    const refresh = queueRead();
    const create = queueRead();

    await Promise.resolve();
    expect(events).toEqual(["listen"]);
    listenAck.resolve(() => {
      events.push("unlisten");
    });
    await Promise.all([refresh, create]);

    expect(events).toEqual(["listen", "create", "acquire", "read"]);
  });

  it("routes a synchronous listener throw through readiness instead of crashing open", async () => {
    const failure = new Error("filesystem events unavailable");
    const listener = new ExplorerFsListenerAuthority(() => {
      throw failure;
    });
    const handle = listener.open(() => undefined);
    await expect(handle.ready).rejects.toBe(failure);
    listener.close();
  });

  it("rejects listener readiness without acquiring or reading", async () => {
    const failure = new Error("listen failed");
    const events: string[] = [];
    const listener = new ExplorerFsListenerAuthority(() =>
      Promise.reject(failure),
    );
    const watch = new ExplorerWatchAuthority(() => {
      events.push("create");
      return {
        async reconcile() {
          events.push("acquire");
        },
        async close() {
          events.push("close");
        },
      };
    });
    const handle = listener.open(() => undefined);
    const subscription = runExplorerReadBarrier({
      listener: handle,
      isCurrent: handle.isCurrent,
      reconcile: () => watch.update("/root", new Set(), { kind: "local" }),
      read: async () => {
        events.push("read");
      },
    });

    await expect(subscription).rejects.toBe(failure);
    expect(events).toEqual([]);
  });

  it("refetches loaded or in-flight directories with a fresh generation", () => {
    const loaded = new Set(["/root/loaded"]);
    const inFlight = new Set(["/root", "/root/pending"]);
    const directories = explorerChangedDirectories(
      ["/root/file.txt", "/root/loaded/child.txt", "/root/pending/child.txt"],
      (path) => loaded.has(path) || inFlight.has(path),
    );

    expect([...directories]).toEqual([
      "/root",
      "/root/loaded",
      "/root/pending",
    ]);
    const stale = { root: "/root", epoch: 3, generation: 1 };
    expect(isExplorerRequestCurrent(stale, "/root", 3, 2)).toBe(false);
    expect(
      isExplorerRequestCurrent(
        { root: "/root", epoch: 3, generation: 2 },
        "/root",
        3,
        2,
      ),
    ).toBe(true);
  });

  it("unlistens a pending Strict cleanup and ignores its stale callbacks", async () => {
    const registrations: Array<{
      callback: (paths: string[]) => void;
      ready: ReturnType<typeof deferred<() => void>>;
    }> = [];
    const events: string[] = [];
    const listener = new ExplorerFsListenerAuthority((callback) => {
      const ready = deferred<() => void>();
      registrations.push({ callback, ready });
      return ready.promise;
    });

    const first = listener.open((paths) => {
      events.push(`first:${paths.join(",")}`);
    });
    listener.close();
    const second = listener.open((paths) => {
      events.push(`second:${paths.join(",")}`);
    });
    registrations[0].ready.resolve(() => {
      events.push("unlisten:1");
    });
    registrations[1].ready.resolve(() => {
      events.push("unlisten:2");
    });
    await Promise.all([first.ready, second.ready]);
    registrations[0].callback(["/stale"]);
    registrations[1].callback(["/current"]);
    listener.close();

    expect(first.isCurrent()).toBe(false);
    expect(second.isCurrent()).toBe(false);
    expect(events).toEqual(["unlisten:1", "second:/current", "unlisten:2"]);
  });
});

describe("Explorer directory read authority", () => {
  it("bounds burst invalidations to one active read and one latest follow-up", async () => {
    const firstRead = deferred<void>();
    const authority = new ExplorerReadAuthority<string>();
    let active = 0;
    let maxActive = 0;
    let attempts = 0;
    let generation = 0;
    const publications: number[] = [];
    const run = async () => {
      attempts += 1;
      const requestGeneration = ++generation;
      active += 1;
      maxActive = Math.max(maxActive, active);
      if (attempts === 1) await firstRead.promise;
      active -= 1;
      if (requestGeneration === generation) {
        publications.push(requestGeneration);
      }
    };
    const queue = () => {
      const dirty = authority.markDirty("/root", 1);
      if (dirty) {
        generation += 1;
        return dirty;
      }
      return authority.request("/root", 1, run);
    };

    const initial = queue();
    await Promise.resolve();
    const burst = [queue(), queue(), queue()];
    expect(attempts).toBe(1);
    expect(maxActive).toBe(1);
    firstRead.resolve();
    await Promise.all([initial, ...burst]);

    expect(attempts).toBe(2);
    expect(maxActive).toBe(1);
    expect(publications).toEqual([5]);
  });

  it("uses synchronous publication state to catch an event before commit", async () => {
    const response = deferred<void>();
    const authority = new ExplorerReadAuthority<string>();
    const mirroredLoaded = new Set<string>();
    let attempts = 0;
    let generation = 0;
    const publications: number[] = [];
    const run = async () => {
      attempts += 1;
      const requestGeneration = ++generation;
      if (attempts === 1) {
        await response.promise;
        mirroredLoaded.add("/root");
        const changed = explorerChangedDirectories(["/root/file.txt"], (path) =>
          mirroredLoaded.has(path),
        );
        for (const path of changed) {
          const dirty = authority.markDirty(path, 1);
          if (dirty) generation += 1;
        }
      }
      if (requestGeneration === generation) {
        publications.push(requestGeneration);
      }
    };

    const worker = authority.request("/root", 1, run);
    response.resolve();
    await worker;

    expect(attempts).toBe(2);
    expect(publications).toEqual([3]);
  });

  it("drops a dirty old-scope follow-up and queues the new scope serially", async () => {
    const oldRead = deferred<void>();
    const authority = new ExplorerReadAuthority<string>();
    const events: string[] = [];
    let active = 0;
    let maxActive = 0;
    let currentScope = 1;
    const oldWorker = authority.request("/same", 1, async () => {
      active += 1;
      maxActive = Math.max(maxActive, active);
      events.push("old:start");
      await oldRead.promise;
      if (currentScope === 1) events.push("old:publish");
      active -= 1;
    });
    authority.markDirty("/same", 1);
    authority.clear();
    currentScope = 2;
    const newWorker = authority.request("/same", 2, async () => {
      active += 1;
      maxActive = Math.max(maxActive, active);
      events.push("new:start");
      events.push("new:publish");
      active -= 1;
    });

    oldRead.resolve();
    await Promise.all([oldWorker, newWorker]);

    expect(maxActive).toBe(1);
    expect(events).toEqual(["old:start", "new:start", "new:publish"]);
  });
});

describe("Explorer active-read watch requirements", () => {
  it("unions coalesced pre-ack A/B requirements until each read settles", async () => {
    const listener = {
      ready: Promise.resolve(),
      isCurrent: () => true,
    };
    const reads = new ExplorerReadAuthority<string>();
    const required = new ExplorerReadRequirementAuthority<string>();
    const expanded = new Set(["/root/expanded"]);
    const targets: string[][] = [];
    const firstTargetStarted = deferred<void>();
    const firstTargetAck = deferred<void>();
    const watches = new ExplorerWatchAuthority(() => ({
      async reconcile(paths) {
        targets.push([...paths]);
        if (targets.length === 1) {
          firstTargetStarted.resolve();
          await firstTargetAck.promise;
        }
      },
      async close() {},
    }));
    const started = {
      A: deferred<void>(),
      B: deferred<void>(),
    };
    const responses = {
      A: deferred<void>(),
      B: deferred<void>(),
    };
    const reconcile = () =>
      watches.update("/root", new Set([...expanded, ...required.paths(1)]), {
        kind: "local",
      });
    const queue = (name: "A" | "B") => {
      const path = `/root/${name}`;
      required.add(path, 1);
      return reads
        .request(path, 1, () =>
          runExplorerReadBarrier({
            listener,
            isCurrent: listener.isCurrent,
            reconcile,
            read: async () => {
              started[name].resolve();
              await responses[name].promise;
            },
          }),
        )
        .finally(async () => {
          if (required.delete(path, 1)) await reconcile();
        });
    };

    const readA = queue("A");
    await firstTargetStarted.promise;
    expect(targets).toEqual([["/root", "/root/expanded", "/root/A"]]);
    const readB = queue("B");
    await Promise.resolve();
    firstTargetAck.resolve();
    await Promise.all([started.A.promise, started.B.promise]);

    const bothRequired = ["/root", "/root/expanded", "/root/A", "/root/B"];
    expect(targets).toEqual([
      ["/root", "/root/expanded", "/root/A"],
      bothRequired,
    ]);
    responses.A.resolve();
    await readA;
    expect(targets[targets.length - 1]).toEqual([
      "/root",
      "/root/expanded",
      "/root/B",
    ]);
    responses.B.resolve();
    await readB;
    expect(targets[targets.length - 1]).toEqual(["/root", "/root/expanded"]);
  });

  it("keeps A required when B begins after A has acknowledged", async () => {
    const listener = {
      ready: Promise.resolve(),
      isCurrent: () => true,
    };
    const reads = new ExplorerReadAuthority<string>();
    const required = new ExplorerReadRequirementAuthority<string>();
    const targets: string[][] = [];
    const bTargetStarted = deferred<void>();
    const bTargetAck = deferred<void>();
    const watches = new ExplorerWatchAuthority(() => ({
      async reconcile(paths) {
        targets.push([...paths]);
        if (targets.length === 2) {
          bTargetStarted.resolve();
          await bTargetAck.promise;
        }
      },
      async close() {},
    }));
    const started = {
      A: deferred<void>(),
      B: deferred<void>(),
    };
    const responses = {
      A: deferred<void>(),
      B: deferred<void>(),
    };
    let bReadStarted = false;
    const reconcile = () =>
      watches.update("/root", new Set(required.paths(7)), { kind: "local" });
    const queue = (name: "A" | "B") => {
      const path = `/root/${name}`;
      required.add(path, 7);
      return reads
        .request(path, 7, () =>
          runExplorerReadBarrier({
            listener,
            isCurrent: listener.isCurrent,
            reconcile,
            read: async () => {
              if (name === "B") bReadStarted = true;
              started[name].resolve();
              await responses[name].promise;
            },
          }),
        )
        .finally(async () => {
          if (required.delete(path, 7)) await reconcile();
        });
    };

    const readA = queue("A");
    await started.A.promise;
    expect(targets).toEqual([["/root", "/root/A"]]);
    const readB = queue("B");
    await bTargetStarted.promise;
    expect(bReadStarted).toBe(false);
    expect(targets[targets.length - 1]).toEqual([
      "/root",
      "/root/A",
      "/root/B",
    ]);
    bTargetAck.resolve();
    await started.B.promise;

    responses.A.resolve();
    await readA;
    expect(targets[targets.length - 1]).toEqual(["/root", "/root/B"]);
    responses.B.resolve();
    await readB;
    expect(targets[targets.length - 1]).toEqual(["/root"]);
  });

  it("does not let stale scope completion remove a replacement requirement", () => {
    const required = new ExplorerReadRequirementAuthority<string>();
    required.add("/same", 1);
    required.clear();
    required.add("/same", 2);

    expect(required.delete("/same", 1)).toBe(false);
    expect(required.paths(2)).toEqual(["/same"]);
  });
});

describe("Explorer request authority", () => {
  it("rejects stale directory request generations", () => {
    const request = { root: "/old", epoch: 4, generation: 2 };
    expect(isExplorerRequestCurrent(request, "/old", 4, 2)).toBe(true);
    expect(isExplorerRequestCurrent(request, "/old", 4, 3)).toBe(false);
    expect(isExplorerRequestCurrent(request, "/new", 5, 2)).toBe(false);
  });
});
