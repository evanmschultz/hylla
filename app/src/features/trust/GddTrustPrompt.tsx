/**
 * Asks the owner to trust a folder an agent's GDD edit was refused for.
 *
 * The refusal happens in another process — the MCP server an agent talks to
 * — which records a request in the shared settings.db. This polls those
 * requests and shows the one dialog. Mounted once, in the main window, so the
 * question never appears twice.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import {
  createHyllaClient,
  HyllaClientError,
  type HyllaClient,
} from "@/lib/hylla";
import * as React from "react";
import { syncRequests } from "./gate";
import { type SaveProblem, TrustDialog } from "./TrustDialog";

/** How often pending requests are read. An agent waits on this, so it is
 * short; the read is one small settings.db range scan. */
export const TRUST_REQUEST_POLL_MS = 1500;

function describe(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}

export function GddTrustPrompt({
  client: injected,
  pollMs = TRUST_REQUEST_POLL_MS,
}: {
  client?: HyllaClient;
  pollMs?: number;
} = {}): React.ReactElement {
  const clientRef = React.useRef<HyllaClient | null>(injected ?? null);
  clientRef.current ??= createHyllaClient();
  const client = clientRef.current;
  const [problem, setProblem] = React.useState<string | null>(null);
  const [slow, setSlow] = React.useState(false);
  // Apart from `problem`, which a good poll clears: a poll says nothing of a save.
  const [saveFailed, setSaveFailed] = React.useState<SaveProblem | null>(null);

  React.useEffect(() => {
    let live = true;
    let inFlight = false;
    const poll = async () => {
      if (inFlight) return;
      inFlight = true;
      try {
        const requests = await client.trustRequests();
        if (!live) return;
        syncRequests(requests);
        setProblem(null);
        setSlow(false);
      } catch (e) {
        if (!live) return;
        // A poll that ran out of time grants nothing and is tried again, so it
        // is no trust failure; only a real refusal reads as one.
        if (e instanceof HyllaClientError && e.timeoutMs !== undefined) {
          setSlow(true);
        } else {
          setSlow(false);
          setProblem(describe(e));
        }
      } finally {
        inFlight = false;
      }
    };
    void poll();
    const timer = setInterval(() => void poll(), pollMs);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [client, pollMs]);

  return (
    <>
      <TrustDialog client={client} onError={setSaveFailed} />
      {saveFailed ? (
        <Alert
          variant="destructive"
          data-tone="error"
          data-testid="trust-prompt-save-error"
          className="fixed right-4 bottom-4 z-50 w-auto max-w-sm"
        >
          <AlertTitle>{saveFailed.title}</AlertTitle>
          <AlertDescription>{saveFailed.words}</AlertDescription>
        </Alert>
      ) : problem ? (
        <Alert
          variant="destructive"
          data-tone="error"
          data-testid="trust-prompt-error"
          className="fixed right-4 bottom-4 z-50 w-auto max-w-sm"
        >
          <AlertTitle>Can&apos;t check folder trust</AlertTitle>
          <AlertDescription>{problem}</AlertDescription>
        </Alert>
      ) : (
        slow && (
          <Alert
            role="status"
            data-testid="trust-prompt-slow"
            // It offers nothing to press and can last, so a click on what it
            // covers still lands there.
            className="pointer-events-none fixed right-4 bottom-4 z-50 w-auto max-w-sm"
          >
            <AlertTitle>The app is slow to answer</AlertTitle>
            <AlertDescription>
              It will keep trying to read folder requests. Nothing is trusted
              until you say so.
            </AlertDescription>
          </Alert>
        )
      )}
    </>
  );
}
