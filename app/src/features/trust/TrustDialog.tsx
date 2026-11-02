/**
 * "Trust this folder?" — asked when an agent's GDD edit was refused for a
 * path with no trust decision. Shows the queue head: the path verbatim, its
 * kind, and three answers — trust, don't trust (both persisted), or not now.
 *
 * STRICT-MODE: the open state derives from the single queue head and enqueue
 * is idempotent, so one dialog shows even under React 19 double-mount.
 * A11y: shadcn `Dialog` is a Radix modal (focus trap, `role="dialog"`, Esc);
 * Esc and an overlay click mean "not now" — never a decision.
 *
 * IN-FLIGHT GUARD: an answer is async. While one resolves, every control and
 * dismissal is disabled so the head cannot be answered twice. `busy` clears
 * on a failure (the head stays queued, retryable).
 */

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
import { type HyllaClient, HyllaClientError } from "@/lib/hylla";
import * as React from "react";
import { denyFolder, dismissAction, grantFolder } from "./gate";
import type { TrustPendingAction } from "./store";
import { useTrustStore } from "./store";

/** A failed answer, as a person reads it. */
export interface SaveProblem {
  title: string;
  words: string;
}

/**
 * A save that ran out of time may still land, so saying it failed would be
 * wrong; only a real refusal says so, in its own words.
 */
function saveProblem(err: unknown): SaveProblem {
  if (err instanceof HyllaClientError && err.timeoutMs !== undefined) {
    return {
      title: "Your answer may not have been saved",
      words:
        "The app is slow to answer. Try again, or check Settings > Trusted folders.",
    };
  }
  return {
    title: "Couldn't save your answer",
    words: err instanceof Error ? err.message : String(err),
  };
}

/** Props: the live client and the caller's error surface. */
export interface TrustDialogProps {
  /** Live client — the persist and clear target. */
  client: HyllaClient;
  /**
   * Surface for a failed answer (never console-only). `null` when it no longer
   * stands: the person answered again, or the folder's question has gone.
   */
  onError: (problem: SaveProblem | null) => void;
}

/** Renders the pending decision, or nothing when the queue is empty. */
export function TrustDialog({
  client,
  onError,
}: TrustDialogProps): React.ReactElement {
  const head = useTrustStore((s) => s.queue[0] ?? null);
  return (
    <TrustDecision
      key={head?.instanceId ?? "empty"}
      head={head}
      client={client}
      onError={onError}
    />
  );
}

interface TrustDecisionProps extends TrustDialogProps {
  head: TrustPendingAction | null;
}

/** One queue-head lifetime: its busy latch and error belong to this head only. */
function TrustDecision({
  head,
  client,
  onError,
}: TrustDecisionProps): React.ReactElement {
  const [busy, setBusy] = React.useState(false);
  // Set and read in the same tick, before any await: a double click lands
  // before React applies `disabled`, and the state value alone is stale there.
  const resolvingRef = React.useRef(false);
  const [problem, setProblem] = React.useState<SaveProblem | null>(null);

  React.useEffect(() => () => onError(null), [onError]);

  const answer = React.useCallback(
    async (
      act: (client: HyllaClient, head: TrustPendingAction) => Promise<void>,
    ) => {
      if (!head || resolvingRef.current) return;
      resolvingRef.current = true;
      setBusy(true);
      setProblem(null);
      onError(null);
      try {
        await act(client, head);
      } catch (e) {
        const failed = saveProblem(e);
        setProblem(failed);
        onError(failed);
        resolvingRef.current = false;
        setBusy(false);
      }
    },
    [client, head, onError],
  );

  return (
    <Dialog
      open={head !== null}
      onOpenChange={(open) => {
        if (!open) void answer(dismissAction);
      }}
    >
      {head && (
        <DialogContent showCloseButton={false} data-testid="trust-dialog">
          <DialogHeader>
            <DialogTitle>Trust this folder?</DialogTitle>
            <DialogDescription>
              An agent wants to edit files here.
            </DialogDescription>
          </DialogHeader>

          <div className="flex min-w-0 items-start gap-2">
            <Badge variant="secondary" data-testid="trust-kind">
              {head.kind}
            </Badge>
            {/* Wrapped, never truncated: the owner decides on the whole path. */}
            <code
              className="min-w-0 flex-1 break-all rounded-md bg-muted px-2 py-1 font-mono text-body"
              data-testid="trust-path"
            >
              {head.path}
            </code>
          </div>
          <p className="text-small text-muted-foreground">
            Change it later in Settings &gt; Trusted folders.
          </p>
          {problem && (
            <Alert
              variant="destructive"
              data-tone="error"
              data-testid="trust-persist-error"
            >
              <AlertTitle>{problem.title}</AlertTitle>
              <AlertDescription>{problem.words}</AlertDescription>
            </Alert>
          )}

          <DialogFooter>
            <Button
              variant="ghost"
              onClick={() => void answer(dismissAction)}
              disabled={busy}
              data-testid="trust-later"
            >
              Not now
            </Button>
            <Button
              variant="outline"
              onClick={() => void answer(denyFolder)}
              disabled={busy}
              data-testid="trust-deny"
            >
              Don&apos;t trust
            </Button>
            <Button
              onClick={() => void answer(grantFolder)}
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
