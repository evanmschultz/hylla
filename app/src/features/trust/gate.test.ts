// @vitest-environment jsdom

import { desktop } from "@/features/kanban/desktop.test-support";
import type { HyllaClient, TrustRequest } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { denyFolder, dismissAction, grantFolder, syncRequests } from "./gate";
import { useTrustStore } from "./store";

/**
 * The GDD trust prompt's queue and answers, through Hylla's own client on a
 * desktop that records what reaches it; the store is reset per test.
 */

function trustDesktop(opts: { failSet?: boolean } = {}): {
  client: HyllaClient;
  calls: string[];
} {
  const calls: string[] = [];
  const { client } = desktop({
    hylla_trust_set: ({ path, kind, decision }) => {
      calls.push(`set ${decision} ${kind} ${path}`);
      if (opts.failSet) throw "settings.db is locked";
      return null;
    },
    hylla_trust_request_clear: ({ path }) => {
      calls.push(`clear ${path}`);
      return true;
    },
  });
  return { client, calls };
}

const A: TrustRequest = { path: "/w/a", kind: "repo" };
const B: TrustRequest = { path: "/w/b", kind: "dir" };

function queued(): string[] {
  return useTrustStore.getState().queue.map((a) => a.path);
}

function head() {
  const h = useTrustStore.getState().queue[0];
  if (!h) throw new Error("nothing queued");
  return h;
}

beforeEach(() => useTrustStore.getState().reset());
afterEach(() => clearMocks());

describe("syncRequests", () => {
  it("offers each pending request once, in order", () => {
    syncRequests([A, B]);
    syncRequests([A, B]);
    expect(queued()).toEqual(["/w/a", "/w/b"]);
  });

  it("withdraws an offer whose request is gone, head included", () => {
    syncRequests([A, B]);
    syncRequests([B]);
    expect(queued()).toEqual(["/w/b"]);
    syncRequests([]);
    expect(queued()).toEqual([]);
  });
});

describe("answers", () => {
  it("trust folder persists trusted, then clears the request and the offer", async () => {
    const { client, calls } = trustDesktop();
    syncRequests([A]);
    await grantFolder(client, head());
    expect(calls).toEqual(["set trusted repo /w/a", "clear /w/a"]);
    expect(queued()).toEqual([]);
  });

  it("don't trust persists denied", async () => {
    const { client, calls } = trustDesktop();
    syncRequests([B]);
    await denyFolder(client, head());
    expect(calls).toEqual(["set denied dir /w/b", "clear /w/b"]);
    expect(queued()).toEqual([]);
  });

  it("not now decides nothing", async () => {
    const { client, calls } = trustDesktop();
    syncRequests([A]);
    await dismissAction(client, head());
    expect(calls).toEqual(["clear /w/a"]);
    expect(queued()).toEqual([]);
  });

  it("a failed save keeps the offer queued and clears nothing", async () => {
    const { client, calls } = trustDesktop({ failSet: true });
    syncRequests([A]);
    await expect(grantFolder(client, head())).rejects.toThrow("locked");
    expect(calls).toEqual(["set trusted repo /w/a"]);
    expect(queued()).toEqual(["/w/a"]);
  });

  it("a stale answer never pops a different head", async () => {
    const { client } = trustDesktop();
    syncRequests([A]);
    const stale = head();
    syncRequests([]);
    syncRequests([A, B]);
    const fresh = head();
    await grantFolder(client, stale);
    expect(head().instanceId).toBe(fresh.instanceId);
  });
});
