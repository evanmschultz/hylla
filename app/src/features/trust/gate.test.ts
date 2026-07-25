import { beforeEach, describe, expect, it, vi } from "vitest";

import type { HyllaClient, TrustDecision } from "@/lib/hylla";

import { denyAction, grantFolder, grantOnce, guardTrust } from "./gate";
import { useTrustStore } from "./store";

/**
 * Trust pre-gate unit coverage (DL-26 R3) — queue idempotency + session-only
 * once-grants + the four `guardTrust` routes. A thin stub client (FE unit test,
 * swappable-seam policy — backend paths stay no-mocks) drives each decision; the
 * store is reset per test for isolation.
 */

/** Minimal client stub — only the trust surface the gate touches is implemented. */
function stubClient(decision: TrustDecision): {
  client: HyllaClient;
  checks: string[];
  sets: Array<{ path: string; kind: string; decision: string }>;
} {
  const checks: string[] = [];
  const sets: Array<{ path: string; kind: string; decision: string }> = [];
  const client = {
    trustCheck: async (path: string) => {
      checks.push(path);
      return decision;
    },
    trustSet: async (path: string, kind: string, d: string) => {
      sets.push({ path, kind, decision: d });
    },
  } as unknown as HyllaClient;
  return { client, checks, sets };
}

beforeEach(() => useTrustStore.getState().reset());

describe("guardTrust routing", () => {
  it("runs directly when trusted (no dialog enqueued)", async () => {
    const { client } = stubClient("trusted");
    const run = vi.fn();
    await guardTrust({
      client,
      path: "/r",
      kind: "repo",
      run,
      onDeny: vi.fn(),
      onError: vi.fn(),
    });
    expect(run).toHaveBeenCalledOnce();
    expect(useTrustStore.getState().queue).toHaveLength(0);
  });

  it("aborts + never runs when denied", async () => {
    const { client } = stubClient("denied");
    const run = vi.fn();
    const onDeny = vi.fn();
    await guardTrust({
      client,
      path: "/r",
      kind: "repo",
      run,
      onDeny,
      onError: vi.fn(),
    });
    expect(run).not.toHaveBeenCalled();
    expect(onDeny).toHaveBeenCalledOnce();
  });

  it("enqueues a dialog when unknown (never runs yet)", async () => {
    const { client } = stubClient("unknown");
    const run = vi.fn();
    await guardTrust({
      client,
      path: "/r",
      kind: "repo",
      run,
      onDeny: vi.fn(),
      onError: vi.fn(),
    });
    expect(run).not.toHaveBeenCalled();
    expect(useTrustStore.getState().queue).toHaveLength(1);
    expect(useTrustStore.getState().queue[0].path).toBe("/r");
  });

  it("fails closed on a trustCheck throw (surface error, never run)", async () => {
    const client = {
      trustCheck: async () => {
        throw new Error("boom");
      },
    } as unknown as HyllaClient;
    const run = vi.fn();
    const onError = vi.fn();
    await guardTrust({
      client,
      path: "/r",
      kind: "repo",
      run,
      onDeny: vi.fn(),
      onError,
    });
    expect(run).not.toHaveBeenCalled();
    expect(onError).toHaveBeenCalledWith("boom");
  });
});

describe("queue idempotency (StrictMode double-enqueue)", () => {
  it("keeps a single entry for the same path", async () => {
    const { client } = stubClient("unknown");
    const req = {
      client,
      path: "/r",
      kind: "repo" as const,
      run: vi.fn(),
      onDeny: vi.fn(),
      onError: vi.fn(),
    };
    await guardTrust(req);
    await guardTrust(req);
    expect(useTrustStore.getState().queue).toHaveLength(1);
  });
});

describe("grants", () => {
  it("grantFolder persists via trustSet, dequeues, re-dispatches", async () => {
    const { client, sets } = stubClient("unknown");
    const run = vi.fn();
    await guardTrust({
      client,
      path: "/r",
      kind: "repo",
      run,
      onDeny: vi.fn(),
      onError: vi.fn(),
    });
    await grantFolder(client, useTrustStore.getState().queue[0]);
    expect(sets).toEqual([{ path: "/r", kind: "repo", decision: "trusted" }]);
    expect(run).toHaveBeenCalledOnce();
    expect(useTrustStore.getState().queue).toHaveLength(0);
  });

  it("grantOnce is session-only (no trustSet) and re-asks after reset", async () => {
    const { client, sets } = stubClient("unknown");
    const run = vi.fn();
    await guardTrust({
      client,
      path: "/r",
      kind: "repo",
      run,
      onDeny: vi.fn(),
      onError: vi.fn(),
    });
    grantOnce(useTrustStore.getState().queue[0]);
    expect(sets).toHaveLength(0);
    expect(run).toHaveBeenCalledOnce();
    // Session grant → a second guard on the same path runs directly (no dialog).
    await guardTrust({
      client,
      path: "/r",
      kind: "repo",
      run,
      onDeny: vi.fn(),
      onError: vi.fn(),
    });
    expect(run).toHaveBeenCalledTimes(2);
    expect(useTrustStore.getState().queue).toHaveLength(0);

    // Reload semantics: reset clears the session map → the path is asked again.
    useTrustStore.getState().reset();
    await guardTrust({
      client,
      path: "/r",
      kind: "repo",
      run,
      onDeny: vi.fn(),
      onError: vi.fn(),
    });
    expect(useTrustStore.getState().queue).toHaveLength(1);
  });

  it("explicit persisted deny supersedes a session once-grant (authority)", async () => {
    // Session once-grant on an unknown path.
    const unk = stubClient("unknown");
    const run = vi.fn();
    await guardTrust({
      client: unk.client,
      path: "/r",
      kind: "repo",
      run,
      onDeny: vi.fn(),
      onError: vi.fn(),
    });
    grantOnce(useTrustStore.getState().queue[0]);
    expect(run).toHaveBeenCalledOnce();
    // The SAME path is later persisted DENIED → the stored deny must win: the
    // guarded action does NOT re-run, deny fires, and the stale grant is cleared
    // (regression P4: once-grant-first let the session grant bypass the deny).
    const denied = stubClient("denied");
    const onDeny = vi.fn();
    await guardTrust({
      client: denied.client,
      path: "/r",
      kind: "repo",
      run,
      onDeny,
      onError: vi.fn(),
    });
    expect(run).toHaveBeenCalledOnce();
    expect(onDeny).toHaveBeenCalledOnce();
    expect(useTrustStore.getState().isGrantedOnce("/r")).toBe(false);
  });

  it("denyAction dequeues + fires the abort continuation", async () => {
    const { client } = stubClient("unknown");
    const onDeny = vi.fn();
    await guardTrust({
      client,
      path: "/r",
      kind: "repo",
      run: vi.fn(),
      onDeny,
      onError: vi.fn(),
    });
    denyAction(useTrustStore.getState().queue[0]);
    expect(onDeny).toHaveBeenCalledOnce();
    expect(useTrustStore.getState().queue).toHaveLength(0);
  });
});

describe("identity-keyed dequeue (stale-continuation race)", () => {
  it("a stale continuation never pops a DIFFERENT head", async () => {
    const { client } = stubClient("unknown");
    const a = {
      client,
      path: "/a",
      kind: "repo" as const,
      run: vi.fn(),
      onDeny: vi.fn(),
      onError: vi.fn(),
    };
    const b = {
      client,
      path: "/b",
      kind: "repo" as const,
      run: vi.fn(),
      onDeny: vi.fn(),
      onError: vi.fn(),
    };
    await guardTrust(a);
    await guardTrust(b);
    expect(useTrustStore.getState().queue).toHaveLength(2);

    const headA = useTrustStore.getState().queue[0];
    denyAction(headA); // resolves A → head becomes B
    expect(useTrustStore.getState().queue.map((q) => q.key)).toEqual(["/b"]);

    // Stale re-fire of A's continuation must be a NO-OP: keyed dequeue sees the
    // head is now B, so it cannot pop B (regression: blind slice(1) would).
    denyAction(headA);
    expect(useTrustStore.getState().queue.map((q) => q.key)).toEqual(["/b"]);
  });

  it("stale same-path grant cannot consume or run a replacement", async () => {
    let resolvePersist: (() => void) | undefined;
    const client = {
      trustCheck: async () => "unknown" as const,
      trustSet: () =>
        new Promise<void>((resolve) => {
          resolvePersist = resolve;
        }),
    } as unknown as HyllaClient;
    const runA = vi.fn();
    await guardTrust({
      client,
      path: "/same",
      kind: "repo",
      run: runA,
      onDeny: vi.fn(),
      onError: vi.fn(),
    });
    const actionA = useTrustStore.getState().queue[0];
    const pendingGrant = grantFolder(client, actionA);

    useTrustStore.getState().reset();
    const runB = vi.fn();
    await guardTrust({
      client,
      path: "/same",
      kind: "repo",
      run: runB,
      onDeny: vi.fn(),
      onError: vi.fn(),
    });
    const actionB = useTrustStore.getState().queue[0];
    expect(actionB.instanceId).not.toBe(actionA.instanceId);

    resolvePersist?.();
    await pendingGrant;
    expect(useTrustStore.getState().queue).toEqual([actionB]);
    expect(runA).not.toHaveBeenCalled();
    expect(runB).not.toHaveBeenCalled();
  });

  it("stale same-path deny cannot consume or deny a replacement", async () => {
    const { client } = stubClient("unknown");
    const denyA = vi.fn();
    await guardTrust({
      client,
      path: "/same",
      kind: "repo",
      run: vi.fn(),
      onDeny: denyA,
      onError: vi.fn(),
    });
    const actionA = useTrustStore.getState().queue[0];

    useTrustStore.getState().reset();
    const denyB = vi.fn();
    await guardTrust({
      client,
      path: "/same",
      kind: "repo",
      run: vi.fn(),
      onDeny: denyB,
      onError: vi.fn(),
    });
    const actionB = useTrustStore.getState().queue[0];
    expect(actionB.instanceId).not.toBe(actionA.instanceId);

    denyAction(actionA);
    expect(useTrustStore.getState().queue).toEqual([actionB]);
    expect(denyA).not.toHaveBeenCalled();
    expect(denyB).not.toHaveBeenCalled();
  });
});
