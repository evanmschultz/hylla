/**
 * Asks the owner to trust a folder an agent's GDD edit was refused for.
 *
 * The refusal happens in another process — the MCP server an agent talks to
 * — which records a request in the shared settings.db. This polls those
 * requests and shows the one dialog. Mounted once, in the main window, so the
 * question never appears twice.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { createHyllaClient, type HyllaClient } from "@/lib/hylla";
import * as React from "react";
import { syncRequests } from "./gate";
import { TrustDialog } from "./TrustDialog";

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
      } catch (e) {
        if (live) setProblem(describe(e));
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
      <TrustDialog client={client} onError={setProblem} />
      {problem && (
        <Alert
          variant="destructive"
          data-tone="error"
          data-testid="trust-prompt-error"
          className="fixed right-4 bottom-4 z-50 w-auto max-w-sm"
        >
          <AlertTitle>Can&apos;t check folder trust</AlertTitle>
          <AlertDescription>{problem}</AlertDescription>
        </Alert>
      )}
    </>
  );
}
