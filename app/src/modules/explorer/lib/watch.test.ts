import { describe, expect, it, vi } from "vitest";
import {
  ExplorerWatchCoordinator,
  type WatchLeaseAddWire,
  type WatchLeaseCloseWire,
  type WatchLeaseOutcome,
  type WatchLeaseReleaseWire,
  type WatchLeaseResponse,
  WatchLeaseSession,
  type WatchLeaseStatus,
  type WatchLeaseTransport,
} from "./watch";

describe("watch coordinator rooted at /", () => {
  it("watch_coordinator_root_slash_adds_expanded_children", async () => {
    const added: string[] = [];
    const coordinator = new ExplorerWatchCoordinator("t", {
      add: async (paths) => {
        added.push(...paths);
      },
      remove: async () => {},
    });
    await coordinator.reconcile("/", new Set(["/Users"]));
    expect([...coordinator.confirmedPaths()].sort()).toEqual(["/", "/Users"]);
    expect(added.sort()).toEqual(["/", "/Users"]);
  });
});

function deferred<T>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function uuid(index: number): string {
  return `00000000-0000-4000-8000-${index.toString(16).padStart(12, "0")}`;
}

function uuidFactory(start = 1): () => string {
  let next = start;
  return () => uuid(next++);
}

function leaseOutcome(
  leaseId: string,
  status: WatchLeaseStatus,
  requestId: string | null = null,
  canonical: string | null = null,
): WatchLeaseOutcome {
  return { requestId, leaseId, status, canonical, message: null };
}

function acquireResponse(
  wire: WatchLeaseAddWire,
  status: WatchLeaseStatus = "accepted",
): WatchLeaseResponse {
  return {
    outcomes: wire.leaseRequests.map((request) =>
      leaseOutcome(
        request.leaseId,
        status,
        request.requestId,
        status === "accepted" ? request.path : null,
      ),
    ),
  };
}

function releaseResponse(wire: WatchLeaseReleaseWire): WatchLeaseResponse {
  return {
    outcomes: wire.leaseReleases.map(({ leaseId }) =>
      leaseOutcome(leaseId, "accepted"),
    ),
  };
}

describe("Watch lease session authority", () => {
  it("rotates the worker before same-turn reconcile work is requested", async () => {
    const acquireAck = deferred<WatchLeaseResponse>();
    const acquireCalls: WatchLeaseAddWire[] = [];
    let followup: Promise<void> | undefined;
    let injectFollowup = true;
    const transport: WatchLeaseTransport = {
      acquire(wire) {
        acquireCalls.push(structuredClone(wire));
        return acquireAck.promise;
      },
      async release(wire) {
        return "leaseReleases" in wire
          ? releaseResponse(wire)
          : { outcomes: [] };
      },
    };
    let session!: WatchLeaseSession;
    session = new WatchLeaseSession(
      { kind: "local" },
      {
        transport,
        randomUUID: uuidFactory(),
        beforeWorkerSettles() {
          if (!injectFollowup) return;
          injectFollowup = false;
          followup = session.reconcile(["/root"]);
        },
      },
    );

    const initial = session.reconcile([]);
    await initial;
    expect(followup).toBeDefined();
    expect(followup).not.toBe(initial);
    expect(acquireCalls).toHaveLength(1);
    let followupSettled = false;
    void followup?.then(() => {
      followupSettled = true;
    });
    await Promise.resolve();
    expect(followupSettled).toBe(false);
    acquireAck.resolve(acquireResponse(acquireCalls[0]));
    await followup;
    expect([...session.activePaths()]).toEqual(["/root"]);
  });

  it("rotates the worker before same-turn close and awaits closeOwner", async () => {
    const closeAck = deferred<WatchLeaseResponse>();
    const calls: string[] = [];
    let closePromise: Promise<void> | undefined;
    let injectClose = true;
    const transport: WatchLeaseTransport = {
      async acquire(wire) {
        return acquireResponse(wire);
      },
      release(wire) {
        if ("leaseReleases" in wire)
          return Promise.resolve(releaseResponse(wire));
        calls.push("closeOwner");
        return closeAck.promise;
      },
    };
    let session!: WatchLeaseSession;
    session = new WatchLeaseSession(
      { kind: "local" },
      {
        transport,
        randomUUID: uuidFactory(),
        beforeWorkerSettles() {
          if (!injectClose) return;
          injectClose = false;
          closePromise = session.close();
        },
      },
    );

    const initial = session.reconcile([]);
    await initial;
    expect(closePromise).toBeDefined();
    expect(closePromise).not.toBe(initial);
    expect(calls).toEqual(["closeOwner"]);
    let closeSettled = false;
    void closePromise?.then(() => {
      closeSettled = true;
    });
    await Promise.resolve();
    expect(closeSettled).toBe(false);
    closeAck.resolve({ outcomes: [] });
    await closePromise;
    expect(closeSettled).toBe(true);
  });

  it("uses a fresh terminal owner for Strict cleanup replay", async () => {
    const calls: Array<
      | { kind: "acquire"; wire: WatchLeaseAddWire }
      | {
          kind: "release";
          wire: WatchLeaseReleaseWire | WatchLeaseCloseWire;
        }
    > = [];
    const transport: WatchLeaseTransport = {
      async acquire(wire) {
        calls.push({ kind: "acquire", wire });
        return acquireResponse(wire);
      },
      async release(wire) {
        calls.push({ kind: "release", wire });
        return "leaseReleases" in wire
          ? releaseResponse(wire)
          : { outcomes: [] };
      },
    };
    const ids = uuidFactory();
    const first = new WatchLeaseSession(
      { kind: "local" },
      { transport, randomUUID: ids },
    );
    await first.reconcile(["/root"]);
    await first.close();
    const second = new WatchLeaseSession(
      { kind: "local" },
      { transport, randomUUID: ids },
    );
    await second.reconcile(["/root"]);

    expect(first.ownerId()).not.toBe(second.ownerId());
    expect(
      calls.map(({ kind, wire }) => ("closeOwner" in wire ? "close" : kind)),
    ).toEqual(["acquire", "release", "close", "acquire"]);
    await expect(first.reconcile(["/root"])).rejects.toThrow("closed");
    expect([...second.activePaths()]).toEqual(["/root"]);
  });

  it("retries a lost acquire response with identical identities", async () => {
    const acquireCalls: WatchLeaseAddWire[] = [];
    const serverLeases = new Set<string>();
    const transport: WatchLeaseTransport = {
      async acquire(wire) {
        acquireCalls.push(structuredClone(wire));
        for (const request of wire.leaseRequests) {
          serverLeases.add(request.leaseId);
        }
        if (acquireCalls.length === 1) throw new Error("response lost");
        return acquireResponse(wire);
      },
      async release(wire) {
        if ("leaseReleases" in wire) {
          for (const release of wire.leaseReleases) {
            serverLeases.delete(release.leaseId);
          }
          return releaseResponse(wire);
        }
        return { outcomes: [] };
      },
    };
    const session = new WatchLeaseSession(
      { kind: "local" },
      {
        transport,
        retry: () => Promise.resolve(),
        randomUUID: uuidFactory(),
      },
    );

    await session.reconcile(["/root"]);
    expect(acquireCalls).toHaveLength(2);
    expect(acquireCalls[1]).toEqual(acquireCalls[0]);
    expect(serverLeases.size).toBe(1);
    expect([...session.activePaths()]).toEqual(["/root"]);
  });

  it("cancels an unresolved old-root acquire with the same leaseId", async () => {
    const oldResponse = deferred<WatchLeaseResponse>();
    const calls: Array<
      | { kind: "acquire"; wire: WatchLeaseAddWire }
      | { kind: "release"; wire: WatchLeaseReleaseWire }
    > = [];
    let acquireCount = 0;
    const transport: WatchLeaseTransport = {
      acquire(wire) {
        calls.push({ kind: "acquire", wire: structuredClone(wire) });
        acquireCount += 1;
        return acquireCount === 1
          ? oldResponse.promise
          : Promise.resolve(acquireResponse(wire));
      },
      async release(wire) {
        if (!("leaseReleases" in wire)) return { outcomes: [] };
        calls.push({ kind: "release", wire: structuredClone(wire) });
        return releaseResponse(wire);
      },
    };
    const session = new WatchLeaseSession(
      { kind: "local" },
      {
        transport,
        retry: () => Promise.resolve(),
        randomUUID: uuidFactory(),
      },
    );

    const oldDrain = session.reconcile(["/old"]);
    await Promise.resolve();
    const oldLeaseId = (
      calls[0] as { kind: "acquire"; wire: WatchLeaseAddWire }
    ).wire.leaseRequests[0].leaseId;
    const newDrain = session.reconcile(["/new"]);
    oldResponse.reject(new Error("old acquire response lost"));
    await Promise.all([oldDrain, newDrain]);

    expect(
      calls.map(
        (call) =>
          `${call.kind}:${
            call.kind === "acquire"
              ? call.wire.leaseRequests[0].path
              : call.wire.leaseReleases[0].leaseId
          }`,
      ),
    ).toEqual(["acquire:/old", `release:${oldLeaseId}`, "acquire:/new"]);
    expect(
      (calls[1] as { kind: "release"; wire: WatchLeaseReleaseWire }).wire
        .leaseReleases[0].leaseId,
    ).toBe(oldLeaseId);
    expect([...session.activePaths()]).toEqual(["/new"]);
  });

  it("finishes an ambiguous active release before reacquiring the same path", async () => {
    const firstRelease = deferred<WatchLeaseResponse>();
    const acquireCalls: WatchLeaseAddWire[] = [];
    const releaseCalls: WatchLeaseReleaseWire[] = [];
    const serverLeases = new Set<string>();
    const transport: WatchLeaseTransport = {
      async acquire(wire) {
        acquireCalls.push(structuredClone(wire));
        for (const request of wire.leaseRequests) {
          serverLeases.add(request.leaseId);
        }
        return acquireResponse(wire);
      },
      release(wire) {
        if (!("leaseReleases" in wire)) {
          return Promise.resolve({ outcomes: [] });
        }
        releaseCalls.push(structuredClone(wire));
        for (const release of wire.leaseReleases) {
          serverLeases.delete(release.leaseId);
        }
        return releaseCalls.length === 1
          ? firstRelease.promise
          : Promise.resolve(releaseResponse(wire));
      },
    };
    const session = new WatchLeaseSession(
      { kind: "local" },
      {
        transport,
        retry: () => Promise.resolve(),
        randomUUID: uuidFactory(),
      },
    );

    await session.reconcile(["/root"]);
    const oldLeaseId = acquireCalls[0].leaseRequests[0].leaseId;
    const remove = session.reconcile([]);
    await vi.waitFor(() => expect(releaseCalls).toHaveLength(1));
    const readd = session.reconcile(["/root"]);
    firstRelease.reject(new Error("release response lost"));
    await Promise.all([remove, readd]);

    expect(releaseCalls).toHaveLength(2);
    expect(releaseCalls[0]).toEqual(releaseCalls[1]);
    expect(releaseCalls[0].leaseReleases[0].leaseId).toBe(oldLeaseId);
    expect(acquireCalls).toHaveLength(2);
    expect(acquireCalls[1].leaseRequests[0].leaseId).not.toBe(oldLeaseId);
    expect([...serverLeases]).toEqual([
      acquireCalls[1].leaseRequests[0].leaseId,
    ]);
    expect([...session.activePaths()]).toEqual(["/root"]);
  });

  it("finishes an ambiguous pending cancellation before reacquiring the same path", async () => {
    const firstAcquire = deferred<WatchLeaseResponse>();
    const firstRelease = deferred<WatchLeaseResponse>();
    const acquireCalls: WatchLeaseAddWire[] = [];
    const releaseCalls: WatchLeaseReleaseWire[] = [];
    const serverLeases = new Set<string>();
    const transport: WatchLeaseTransport = {
      acquire(wire) {
        acquireCalls.push(structuredClone(wire));
        for (const request of wire.leaseRequests) {
          serverLeases.add(request.leaseId);
        }
        return acquireCalls.length === 1
          ? firstAcquire.promise
          : Promise.resolve(acquireResponse(wire));
      },
      release(wire) {
        if (!("leaseReleases" in wire)) {
          return Promise.resolve({ outcomes: [] });
        }
        releaseCalls.push(structuredClone(wire));
        for (const release of wire.leaseReleases) {
          serverLeases.delete(release.leaseId);
        }
        return releaseCalls.length === 1
          ? firstRelease.promise
          : Promise.resolve(releaseResponse(wire));
      },
    };
    const session = new WatchLeaseSession(
      { kind: "local" },
      {
        transport,
        retry: () => Promise.resolve(),
        randomUUID: uuidFactory(),
      },
    );

    const initial = session.reconcile(["/root"]);
    await vi.waitFor(() => expect(acquireCalls).toHaveLength(1));
    const oldLeaseId = acquireCalls[0].leaseRequests[0].leaseId;
    const cancel = session.reconcile([]);
    firstAcquire.reject(new Error("acquire response lost"));
    await vi.waitFor(() => expect(releaseCalls).toHaveLength(1));
    const readd = session.reconcile(["/root"]);
    firstRelease.reject(new Error("release response lost"));
    await Promise.all([initial, cancel, readd]);

    expect(releaseCalls).toHaveLength(2);
    expect(releaseCalls[0]).toEqual(releaseCalls[1]);
    expect(releaseCalls[0].leaseReleases[0].leaseId).toBe(oldLeaseId);
    expect(acquireCalls).toHaveLength(2);
    expect(acquireCalls[1].leaseRequests[0].leaseId).not.toBe(oldLeaseId);
    expect([...serverLeases]).toEqual([
      acquireCalls[1].leaseRequests[0].leaseId,
    ]);
    expect([...session.activePaths()]).toEqual(["/root"]);
  });

  it("serializes close behind ambiguous acquire cancellation", async () => {
    const acquireAck = deferred<WatchLeaseResponse>();
    const calls: Array<
      | { kind: "acquire"; wire: WatchLeaseAddWire }
      | {
          kind: "release";
          wire: WatchLeaseReleaseWire | WatchLeaseCloseWire;
        }
    > = [];
    const transport: WatchLeaseTransport = {
      acquire(wire) {
        calls.push({ kind: "acquire", wire: structuredClone(wire) });
        return acquireAck.promise;
      },
      async release(wire) {
        calls.push({ kind: "release", wire: structuredClone(wire) });
        return "leaseReleases" in wire
          ? releaseResponse(wire)
          : { outcomes: [] };
      },
    };
    const session = new WatchLeaseSession(
      { kind: "local" },
      {
        transport,
        retry: () => Promise.resolve(),
        randomUUID: uuidFactory(),
      },
    );

    const reconcile = session.reconcile(["/root"]);
    await Promise.resolve();
    const leaseId = (calls[0] as { kind: "acquire"; wire: WatchLeaseAddWire })
      .wire.leaseRequests[0].leaseId;
    const close = session.close();
    acquireAck.reject(new Error("response lost during close"));
    await Promise.all([reconcile, close]);

    expect(
      calls.map(({ kind, wire }) =>
        "closeOwner" in wire
          ? "close"
          : kind === "acquire"
            ? "acquire"
            : `release:${wire.leaseReleases[0].leaseId}`,
      ),
    ).toEqual(["acquire", `release:${leaseId}`, "close"]);
  });

  it("keeps policy-ignored paths inactive and retries retryable paths", async () => {
    let retryAcquire = 0;
    const acquireCalls: WatchLeaseAddWire[] = [];
    const transport: WatchLeaseTransport = {
      async acquire(wire) {
        acquireCalls.push(structuredClone(wire));
        return {
          outcomes: wire.leaseRequests.map((request) => {
            const status: WatchLeaseStatus =
              request.path === "/accepted"
                ? "accepted"
                : request.path === "/ignored"
                  ? "policy-ignored"
                  : retryAcquire++ === 0
                    ? "retryable"
                    : "accepted";
            return leaseOutcome(
              request.leaseId,
              status,
              request.requestId,
              status === "accepted" ? request.path : null,
            );
          }),
        };
      },
      async release(wire) {
        return "leaseReleases" in wire
          ? releaseResponse(wire)
          : { outcomes: [] };
      },
    };
    const session = new WatchLeaseSession(
      { kind: "local" },
      {
        transport,
        retry: () => Promise.resolve(),
        randomUUID: uuidFactory(),
      },
    );
    const desired = ["/accepted", "/ignored", "/retry"];

    await session.reconcile(desired);
    expect([...session.activePaths()]).toEqual(["/accepted", "/retry"]);
    expect(acquireCalls).toHaveLength(2);
    expect(acquireCalls[1].leaseRequests.map(({ path }) => path)).toEqual([
      "/retry",
    ]);
    await session.reconcile(desired);
    expect(acquireCalls).toHaveLength(2);
  });

  it("terminalizes a mixed acquire batch, releases accepted leases, and closes the owner", async () => {
    const calls: Array<
      | { kind: "acquire"; wire: WatchLeaseAddWire }
      | {
          kind: "release";
          wire: WatchLeaseReleaseWire | WatchLeaseCloseWire;
        }
    > = [];
    const transport: WatchLeaseTransport = {
      async acquire(wire) {
        calls.push({ kind: "acquire", wire: structuredClone(wire) });
        return {
          outcomes: wire.leaseRequests.map((request) =>
            request.path === "/accepted"
              ? leaseOutcome(
                  request.leaseId,
                  "accepted",
                  request.requestId,
                  request.path,
                )
              : {
                  ...leaseOutcome(
                    request.leaseId,
                    "terminal",
                    request.requestId,
                  ),
                  message: "acquire terminal",
                },
          ),
        };
      },
      async release(wire) {
        calls.push({ kind: "release", wire: structuredClone(wire) });
        return "leaseReleases" in wire
          ? releaseResponse(wire)
          : { outcomes: [] };
      },
    };
    const session = new WatchLeaseSession(
      { kind: "local" },
      { transport, randomUUID: uuidFactory() },
    );

    await expect(session.reconcile(["/accepted", "/terminal"])).rejects.toThrow(
      "acquire terminal",
    );
    const acquire = (calls[0] as { kind: "acquire"; wire: WatchLeaseAddWire })
      .wire;
    const acceptedLeaseId = acquire.leaseRequests[0].leaseId;
    const terminalLeaseId = acquire.leaseRequests[1].leaseId;
    expect(
      calls.map(({ kind, wire }) =>
        "closeOwner" in wire
          ? "close"
          : kind === "acquire"
            ? "acquire"
            : `release:${wire.leaseReleases.map(({ leaseId }) => leaseId).join(",")}`,
      ),
    ).toEqual(["acquire", `release:${acceptedLeaseId}`, "close"]);
    expect(
      (
        calls[2] as {
          kind: "release";
          wire: WatchLeaseCloseWire;
        }
      ).wire,
    ).toMatchObject({ closeOwner: true });
    expect([...session.activePaths()]).toEqual([]);
    const callsAfterFailure = calls.length;
    await expect(session.reconcile(["/new"])).rejects.toThrow(
      "acquire terminal",
    );
    await expect(session.close()).rejects.toThrow("acquire terminal");
    expect(calls).toHaveLength(callsAfterFailure);
    expect(terminalLeaseId).not.toBe(acceptedLeaseId);
  });

  it.each([
    {
      label: "accepted outcome without canonical authority",
      outcome: (wire: WatchLeaseAddWire): WatchLeaseOutcome =>
        leaseOutcome(
          wire.leaseRequests[0].leaseId,
          "accepted",
          wire.leaseRequests[0].requestId,
        ),
    },
    {
      label: "outcome with a non-string message",
      outcome: (wire: WatchLeaseAddWire): WatchLeaseOutcome =>
        ({
          ...leaseOutcome(
            wire.leaseRequests[0].leaseId,
            "retryable",
            wire.leaseRequests[0].requestId,
          ),
          message: 42,
        }) as unknown as WatchLeaseOutcome,
    },
  ])("terminalizes a malformed $label and closes its owner", async ({
    outcome,
  }) => {
    const calls: Array<"acquire" | "release" | "close"> = [];
    let leaseId = "";
    const retry = vi.fn(() => Promise.resolve());
    const transport: WatchLeaseTransport = {
      async acquire(wire) {
        calls.push("acquire");
        leaseId = wire.leaseRequests[0].leaseId;
        return { outcomes: [outcome(wire)] };
      },
      async release(wire) {
        if ("leaseReleases" in wire) {
          calls.push("release");
          return releaseResponse(wire);
        }
        calls.push("close");
        return {
          outcomes: [leaseOutcome(leaseId, "accepted", null, "/root")],
        };
      },
    };
    const session = new WatchLeaseSession(
      { kind: "local" },
      { transport, retry, randomUUID: uuidFactory() },
    );

    await expect(session.reconcile(["/root"])).rejects.toThrow(
      "unknown lease identity",
    );
    expect(calls).toEqual(["acquire", "close"]);
    expect(retry).not.toHaveBeenCalled();
    expect([...session.activePaths()]).toEqual([]);
    const callsAfterFailure = calls.length;
    await expect(session.close()).rejects.toThrow("unknown lease identity");
    expect(calls).toHaveLength(callsAfterFailure);
  });

  it("does not lose newer reconcile work when an older acquire terminalizes", async () => {
    const acquireAck = deferred<WatchLeaseResponse>();
    const acquireCalls: WatchLeaseAddWire[] = [];
    let closeCalls = 0;
    const transport: WatchLeaseTransport = {
      acquire(wire) {
        acquireCalls.push(structuredClone(wire));
        return acquireAck.promise;
      },
      async release(wire) {
        if ("leaseReleases" in wire) return releaseResponse(wire);
        closeCalls += 1;
        return { outcomes: [] };
      },
    };
    const session = new WatchLeaseSession(
      { kind: "local" },
      { transport, randomUUID: uuidFactory() },
    );

    const oldReconcile = session.reconcile(["/old"]);
    await Promise.resolve();
    const newerReconcile = session.reconcile(["/new"]);
    const oldRequest = acquireCalls[0].leaseRequests[0];
    acquireAck.resolve({
      outcomes: [
        {
          ...leaseOutcome(oldRequest.leaseId, "terminal", oldRequest.requestId),
          message: "old acquire terminal",
        },
      ],
    });

    await expect(oldReconcile).rejects.toThrow("old acquire terminal");
    await expect(newerReconcile).rejects.toThrow("old acquire terminal");
    expect(acquireCalls).toHaveLength(1);
    expect(acquireCalls[0].leaseRequests[0].path).toBe("/old");
    expect(closeCalls).toBe(1);
    await expect(session.reconcile(["/new"])).rejects.toThrow(
      "old acquire terminal",
    );
  });

  it("chunks at 256 and drains retryable releases before closeOwner last", async () => {
    const sourceWorkspace: { kind: "wsl"; distro: string } = {
      kind: "wsl",
      distro: "Ubuntu",
    };
    const calls: Array<{
      kind: "acquire" | "release" | "close";
      size: number;
      workspace: string;
    }> = [];
    let firstRelease = true;
    let firstClose = true;
    const transport: WatchLeaseTransport = {
      async acquire(wire) {
        calls.push({
          kind: "acquire",
          size: wire.leaseRequests.length,
          workspace:
            wire.workspace.kind === "wsl" ? wire.workspace.distro : "local",
        });
        return acquireResponse(wire);
      },
      async release(wire) {
        const workspace =
          wire.workspace.kind === "wsl" ? wire.workspace.distro : "local";
        if (!("leaseReleases" in wire)) {
          calls.push({ kind: "close", size: 0, workspace });
          if (firstClose) {
            firstClose = false;
            throw new Error("close response lost");
          }
          return { outcomes: [] };
        }
        calls.push({
          kind: "release",
          size: wire.leaseReleases.length,
          workspace,
        });
        if (firstRelease) {
          firstRelease = false;
          return {
            outcomes: wire.leaseReleases.map(({ leaseId }, index) =>
              leaseOutcome(
                leaseId,
                index === wire.leaseReleases.length - 1
                  ? "retryable"
                  : "accepted",
              ),
            ),
          };
        }
        return releaseResponse(wire);
      },
    };
    const session = new WatchLeaseSession(sourceWorkspace, {
      transport,
      retry: () => Promise.resolve(),
      randomUUID: uuidFactory(),
    });
    const desired = Array.from({ length: 257 }, (_, index) => `/root/${index}`);

    await session.reconcile(desired);
    sourceWorkspace.distro = "Mutated";
    await session.close();

    expect(calls.map(({ kind, size }) => `${kind}:${size}`)).toEqual([
      "acquire:256",
      "acquire:1",
      "release:256",
      "release:2",
      "close:0",
      "close:0",
    ]);
    expect(calls.every(({ workspace }) => workspace === "Ubuntu")).toBe(true);
    expect(calls[calls.length - 1].kind).toBe("close");
    await expect(session.reconcile(["/root"])).rejects.toThrow("closed");
  });

  it("fails a terminal ambiguous release and terminal close without reusing the owner", async () => {
    const delayedAcquire = deferred<WatchLeaseResponse>();
    const calls: Array<
      | { kind: "acquire"; wire: WatchLeaseAddWire }
      | {
          kind: "release";
          wire: WatchLeaseReleaseWire | WatchLeaseCloseWire;
        }
    > = [];
    let acquireCount = 0;
    let terminalLeaseId = "";
    const transport: WatchLeaseTransport = {
      async acquire(wire) {
        calls.push({ kind: "acquire", wire: structuredClone(wire) });
        acquireCount += 1;
        if (acquireCount === 1) throw new Error("acquire response lost");
        return delayedAcquire.promise;
      },
      async release(wire) {
        calls.push({ kind: "release", wire: structuredClone(wire) });
        if ("leaseReleases" in wire) {
          terminalLeaseId = wire.leaseReleases[0].leaseId;
          return {
            outcomes: wire.leaseReleases.map(({ leaseId }) => ({
              ...leaseOutcome(leaseId, "terminal"),
              message: "release terminal",
            })),
          };
        }
        return {
          outcomes: [
            {
              ...leaseOutcome(terminalLeaseId, "terminal"),
              message: "close terminal",
            },
          ],
        };
      },
    };
    const session = new WatchLeaseSession(
      { kind: "local" },
      {
        transport,
        retry: () => Promise.resolve(),
        randomUUID: uuidFactory(),
      },
    );

    const acquire = session.reconcile(["/root"]);
    await vi.waitFor(() => expect(acquireCount).toBe(2));
    const cancel = session.reconcile([]);
    const secondAcquire = (
      calls[1] as { kind: "acquire"; wire: WatchLeaseAddWire }
    ).wire;
    delayedAcquire.resolve(acquireResponse(secondAcquire));

    await expect(Promise.all([acquire, cancel])).rejects.toThrow(
      "release terminal",
    );
    expect(
      calls.map(({ kind, wire }) =>
        kind === "acquire"
          ? `acquire:${wire.leaseRequests[0].leaseId}`
          : "closeOwner" in wire
            ? "close"
            : `release:${wire.leaseReleases[0].leaseId}`,
      ),
    ).toEqual([
      `acquire:${secondAcquire.leaseRequests[0].leaseId}`,
      `acquire:${secondAcquire.leaseRequests[0].leaseId}`,
      `release:${secondAcquire.leaseRequests[0].leaseId}`,
      "close",
    ]);
    expect([...session.activePaths()]).toEqual(["/root"]);
    const callsAtFailure = calls.length;
    await expect(session.reconcile(["/new"])).rejects.toThrow(
      "release terminal",
    );
    await expect(session.close()).rejects.toThrow("release terminal");
    expect(calls).toHaveLength(callsAtFailure);
  });

  it.each([
    {
      label: "policy release",
      release: (wire: WatchLeaseReleaseWire): WatchLeaseResponse => ({
        outcomes: wire.leaseReleases.map(({ leaseId }) =>
          leaseOutcome(leaseId, "policy-ignored"),
        ),
      }),
      error: "policy-ignored",
    },
    {
      label: "malformed release",
      release: (): WatchLeaseResponse => ({ outcomes: [] }),
      error: "did not match",
    },
  ])("fails a $label once without forgetting its lease", async ({
    release,
    error,
  }) => {
    let releaseCalls = 0;
    let closeCalls = 0;
    const transport: WatchLeaseTransport = {
      async acquire(wire) {
        return acquireResponse(wire);
      },
      async release(wire) {
        if ("leaseReleases" in wire) {
          releaseCalls += 1;
          return release(wire);
        }
        closeCalls += 1;
        return {
          outcomes: [leaseOutcome(uuid(998), "terminal")],
        };
      },
    };
    const session = new WatchLeaseSession(
      { kind: "local" },
      { transport, randomUUID: uuidFactory() },
    );

    await session.reconcile(["/root"]);
    await expect(session.reconcile([])).rejects.toThrow(error);
    expect(releaseCalls).toBe(1);
    expect(closeCalls).toBe(1);
    expect([...session.activePaths()]).toEqual(["/root"]);
    await expect(session.reconcile(["/other"])).rejects.toThrow(error);
    expect(releaseCalls).toBe(1);
    expect(closeCalls).toBe(1);
  });

  it("rejects a lease identity already retired by an earlier close retry", async () => {
    let closeCalls = 0;
    let retryCalls = 0;
    const transport: WatchLeaseTransport = {
      async acquire(wire) {
        return acquireResponse(wire);
      },
      async release(wire) {
        if ("leaseReleases" in wire) {
          return {
            outcomes: wire.leaseReleases.map(({ leaseId }, index) =>
              leaseOutcome(leaseId, index === 0 ? "terminal" : "retryable"),
            ),
          };
        }
        closeCalls += 1;
        const leases = [...session.activePaths()].map(
          (path) => acquired.get(path) as string,
        );
        if (closeCalls === 1) {
          return {
            outcomes: [
              leaseOutcome(leases[0], "accepted"),
              leaseOutcome(leases[1], "retryable"),
            ],
          };
        }
        return { outcomes: [leaseOutcome(leases[0], "accepted")] };
      },
    };
    const acquired = new Map<string, string>();
    const recordingTransport: WatchLeaseTransport = {
      acquire: async (wire) => {
        for (const request of wire.leaseRequests) {
          acquired.set(request.path, request.leaseId);
        }
        return transport.acquire(wire);
      },
      release: (wire) => transport.release(wire),
    };
    const session = new WatchLeaseSession(
      { kind: "local" },
      {
        transport: recordingTransport,
        retry: () => {
          retryCalls += 1;
          return Promise.resolve();
        },
        randomUUID: uuidFactory(),
      },
    );

    await session.reconcile(["/one", "/two"]);
    await expect(session.reconcile([])).rejects.toThrow("terminal");
    expect(closeCalls).toBe(2);
    expect(retryCalls).toBe(1);
    expect([...session.activePaths()]).toEqual(["/one", "/two"]);
  });

  it.each([
    {
      label: "foreign terminal identity",
      response: {
        outcomes: [leaseOutcome(uuid(997), "terminal")],
      } satisfies WatchLeaseResponse,
      error: "malformed",
    },
    {
      label: "foreign accepted identity",
      response: {
        outcomes: [leaseOutcome(uuid(996), "accepted")],
      } satisfies WatchLeaseResponse,
      error: "malformed",
    },
    {
      label: "malformed",
      response: { outcomes: null } as unknown as WatchLeaseResponse,
      error: "malformed",
    },
    {
      label: "accepted without a lease identity",
      response: {
        outcomes: [
          {
            requestId: null,
            leaseId: null,
            status: "accepted",
            canonical: null,
            message: null,
          },
        ],
      } satisfies WatchLeaseResponse,
      error: "malformed",
    },
  ])("rejects a $label closeOwner response without retrying", async ({
    response,
    error,
  }) => {
    let closeCalls = 0;
    const transport: WatchLeaseTransport = {
      async acquire(wire) {
        return acquireResponse(wire);
      },
      async release(wire) {
        if ("leaseReleases" in wire) return releaseResponse(wire);
        closeCalls += 1;
        return response;
      },
    };
    const session = new WatchLeaseSession(
      { kind: "local" },
      { transport, randomUUID: uuidFactory() },
    );

    await expect(session.close()).rejects.toThrow(error);
    expect(closeCalls).toBe(1);
    await expect(session.close()).rejects.toThrow(error);
    await expect(session.reconcile(["/root"])).rejects.toThrow(error);
    expect(closeCalls).toBe(1);
  });
});
