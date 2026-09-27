/**
 * The GDD trust prompt's backend legs. A GDD leg (an agent editing through
 * Hylla) that meets a path with no trust decision is refused and leaves a
 * request; the app asks the owner here. Ingest has no trust gate (DL-250).
 *
 * A decision is only ever made by `trustSet`, persisted, so the refusing
 * process — another OS process — sees it on the agent's retry. There is no
 * session-only grant: it could not reach that process.
 */

import type { HyllaClient, TrustRequest } from "@/lib/hylla";
import { type TrustPendingAction, useTrustStore } from "./store";

/** Mint an HMR-resistant identity for one offer. */
function mintTrustInstanceId(): string {
  return `trust-${crypto.randomUUID()}`;
}

/**
 * Brings the queue in line with the backend's pending requests: each new one
 * is offered once, and an offer whose request is gone — decided elsewhere, or
 * cleared — is withdrawn.
 */
export function syncRequests(requests: TrustRequest[]): void {
  const store = useTrustStore.getState();
  store.retainPending(new Set(requests.map((r) => r.path)));
  for (const r of requests) {
    store.enqueue({
      key: r.path,
      instanceId: mintTrustInstanceId(),
      path: r.path,
      kind: r.kind,
    });
  }
}

/**
 * Persists `decision` for the offer's path, then drops its request and pops
 * it. A `trustSet` failure rejects with the offer still queued (retryable),
 * never a silent loss.
 */
async function decide(
  client: HyllaClient,
  action: TrustPendingAction,
  decision: "trusted" | "denied",
): Promise<void> {
  await client.trustSet(action.path, action.kind, decision);
  await client.trustRequestClear(action.path);
  useTrustStore.getState().dequeue(action.instanceId);
}

/** Trusts the folder: the agent's retry proceeds. */
export function grantFolder(
  client: HyllaClient,
  action: TrustPendingAction,
): Promise<void> {
  return decide(client, action, "trusted");
}

/** Denies the folder: GDD refuses it from now on, without asking again. */
export function denyFolder(
  client: HyllaClient,
  action: TrustPendingAction,
): Promise<void> {
  return decide(client, action, "denied");
}

/** Not now: nothing is decided; the next refusal asks again. */
export async function dismissAction(
  client: HyllaClient,
  action: TrustPendingAction,
): Promise<void> {
  await client.trustRequestClear(action.path);
  useTrustStore.getState().dequeue(action.instanceId);
}
