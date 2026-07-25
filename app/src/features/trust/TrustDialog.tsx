/**
 * Trust decision modal (DL-26 R3) — the VS-Code-style "do you trust this?" popup
 * for an `"unknown"` path pre-gated by {@link guardTrust}. Reads the queue HEAD
 * (narrow selector) and is open iff a decision is pending; renders the path
 * VERBATIM + a {@link TrustKind} badge + P1b warnings, and offers the three
 * ratified outcomes: trust-folder (persist), trust-once (session), deny (abort).
 *
 * STRICT-MODE: the open state derives from the single queue head, and enqueue is
 * idempotent — so exactly one dialog shows even under React 19 double-mount.
 * A11y: shadcn `Dialog` is a Radix modal (focus-trap + `role="dialog"` + Esc);
 * Esc / overlay-dismiss routes through {@link denyAction} (dismiss = deny, never
 * a silent pass on an untrusted path).
 *
 * IN-FLIGHT GUARD (authority-surface race): a decision that touches the network
 * ({@link grantFolder}'s `trustSet`) is async. While it is in flight, ALL three
 * footer controls + Esc/overlay-dismiss are disabled (`busy`) so the queue head
 * cannot be double-resolved — no double-persist / double-run and no
 * deny-races-grant (both would pop the head twice + fire two continuations).
 * `busy` clears on head-identity change (decision resolved → next head) or on a
 * `trustSet` failure (head stays queued, retryable).
 */

import * as React from "react";

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import type { HyllaClient } from "@/lib/hylla";

import { denyAction, grantFolder, grantOnce } from "./gate";
import { useTrustStore } from "./store";

/** Props: the live client (for the persist leg) + the caller's error surface. */
export interface TrustDialogProps {
  /** Live client — `trustSet` persist target on the folder grant. */
  client: HyllaClient;
  /** Surface for a `trustSet` transport failure (never console-only). */
  onError: (message: string) => void;
}

/**
 * Renders the pending trust decision, or nothing when the queue is empty.
 * `head` is subscribed narrowly so unrelated store writes don't re-render it.
 */
export function TrustDialog({
  client,
  onError,
}: TrustDialogProps): React.ReactElement {
  const head = useTrustStore((s) => s.queue[0] ?? null);
  // `busy` = a decision for THIS head is resolving (async `trustSet`). Drives the
  // `disabled` attr (visual + Radix onClick suppression).
  const [busy, setBusy] = React.useState(false);
  // Synchronous resolve-latch — the AUTHORITATIVE double-fire guard. Set + read in
  // the same tick BEFORE any async/dispatch, so a hypothetical same-tick double
  // invoke (before React flushes `disabled={busy}`) still resolves the head once.
  // `busy` state alone is a stale closure value — insufficient on its own.
  const resolvingRef = React.useRef(false);
  // In-dialog persist-failure surface — rendered INSIDE `DialogContent` (above
  // the Radix overlay) so a fail-closed error is never dimmed behind the modal.
  const [persistError, setPersistError] = React.useState<string | null>(null);
  // Reset transient state when the head identity changes (decision resolved →
  // next head, or queue drained). Idempotent under StrictMode double-invoke.
  const headKey = head?.key ?? null;
  React.useEffect(() => {
    setBusy(false);
    resolvingRef.current = false;
    setPersistError(null);
  }, [headKey]);

  const onFolder = React.useCallback(async () => {
    if (!head || resolvingRef.current) return;
    resolvingRef.current = true;
    setBusy(true);
    setPersistError(null);
    try {
      await grantFolder(client, head);
      // Success dequeues the head → the effect above clears the latch on re-render.
    } catch (e) {
      // Persist failed — surface loud (in-dialog + launcher) + leave the head
      // queued (retryable); re-enable the controls.
      const msg = e instanceof Error ? e.message : String(e);
      setPersistError(msg);
      onError(msg);
      resolvingRef.current = false;
      setBusy(false);
    }
  }, [client, head, onError]);

  const onOnce = React.useCallback(() => {
    if (!head || resolvingRef.current) return;
    resolvingRef.current = true;
    setBusy(true);
    grantOnce(head);
  }, [head]);

  const onDeny = React.useCallback(() => {
    if (!head || resolvingRef.current) return;
    resolvingRef.current = true;
    setBusy(true);
    denyAction(head);
  }, [head]);

  return (
    <Dialog
      open={head !== null}
      onOpenChange={(open) => {
        // Dismiss (Esc / overlay) === deny — never a silent untrusted pass.
        // Latched: a dismiss must not race an in-flight / already-fired decision.
        if (!open && head && !resolvingRef.current) {
          resolvingRef.current = true;
          denyAction(head);
        }
      }}
    >
      {head && (
        <DialogContent showCloseButton={false} data-testid="trust-dialog">
          <DialogHeader>
            <DialogTitle>Trust this location?</DialogTitle>
            <DialogDescription>
              Hylla only ingests and edits locations you trust. Grant access to
              continue.
            </DialogDescription>
          </DialogHeader>

          <div className="flex flex-col gap-2">
            <div className="flex items-center gap-2">
              <Badge variant="secondary" data-testid="trust-kind">
                {head.kind}
              </Badge>
              <code
                className="min-w-0 flex-1 truncate rounded-md bg-muted px-2 py-1 font-mono text-xs"
                title={head.path}
                data-testid="trust-path"
              >
                {head.path}
              </code>
            </div>
            {head.warnings.length > 0 && (
              <ul
                className="list-disc pl-5 text-xs text-destructive"
                data-testid="trust-warnings"
              >
                {head.warnings.map((w) => (
                  <li key={w}>{w}</li>
                ))}
              </ul>
            )}
            {persistError && (
              <Alert
                variant="destructive"
                data-tone="error"
                data-testid="trust-persist-error"
              >
                <AlertTitle>Couldn&apos;t save trust</AlertTitle>
                <AlertDescription>{persistError}</AlertDescription>
              </Alert>
            )}
          </div>

          <DialogFooter>
            <Button
              variant="ghost"
              onClick={onDeny}
              disabled={busy}
              data-testid="trust-deny"
            >
              Don&apos;t trust
            </Button>
            <Button
              variant="outline"
              onClick={onOnce}
              disabled={busy}
              data-testid="trust-once"
            >
              Trust once
            </Button>
            <Button
              onClick={onFolder}
              disabled={busy}
              data-testid="trust-folder"
            >
              Trust folder
            </Button>
          </DialogFooter>
        </DialogContent>
      )}
    </Dialog>
  );
}
