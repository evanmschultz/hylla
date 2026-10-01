/**
 * Every trust decision the owner has made, and the undo for each. A decision
 * made in the trust popup — "Trust folder" or "Don't trust" — is stored in
 * `settings.db`, so without this list a mistaken click could only be undone
 * from the CLI.
 *
 * Removing a decision never grants anything: the folder goes back to "no
 * decision", which a GDD leg still refuses, so the next agent asks again. That
 * is why removal needs no confirmation step.
 *
 * Below the folders sit the files: each answer to "trust this file?", asked
 * before Hylla opens a file linked to a card. The two never stand in for each
 * other, so they are two lists.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import type { FileTrustRow, HyllaClient, TrustedPath } from "@/lib/hylla";
import { createHyllaClient, HyllaClientError } from "@/lib/hylla";
import { useCallback, useEffect, useMemo, useState } from "react";
import { SectionHeader } from "../components/SectionHeader";

const DECISION_LABEL: Record<TrustedPath["decision"], string> = {
  trusted: "Trusted",
  denied: "Not trusted",
};

const FILE_DECISION_LABEL: Record<FileTrustRow["decision"], string> = {
  trusted: "Trusted: Hylla opens it",
  denied: "Not trusted: Hylla does not open it",
};

function message(err: unknown): string {
  if (err instanceof HyllaClientError) return err.message;
  if (err instanceof Error) return err.message;
  return String(err);
}

function since(decidedAt: number): string {
  return new Date(decidedAt * 1000).toLocaleDateString(undefined, {
    year: "numeric",
    month: "short",
    day: "numeric",
  });
}

type Props = {
  /** Injected in tests; the app builds its own. */
  client?: Pick<
    HyllaClient,
    "trustList" | "trustRevoke" | "fileTrustList" | "fileTrustRevoke"
  >;
};

/**
 * Every answer to "trust this file?", and the undo for each. Removing one
 * grants nothing: the file goes back to not asked, so the next open asks.
 */
function TrustedFiles({
  client,
}: {
  client: Pick<HyllaClient, "fileTrustList" | "fileTrustRevoke">;
}) {
  const [rows, setRows] = useState<FileTrustRow[] | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [busyPath, setBusyPath] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setRows(await client.fileTrustList());
      setLoadError(null);
    } catch (err) {
      setLoadError(message(err));
    }
  }, [client]);

  useEffect(() => {
    void load();
  }, [load]);

  const remove = async (path: string) => {
    setBusyPath(path);
    setActionError(null);
    try {
      await client.fileTrustRevoke(path);
      await load();
    } catch (err) {
      setActionError(message(err));
    } finally {
      setBusyPath(null);
    }
  };

  return (
    <div className="flex flex-col gap-5" data-testid="trusted-files">
      <SectionHeader
        title="Files you were asked about"
        description="Hylla asks before it opens a file linked to a card."
      />

      {loadError ? (
        <Alert
          variant="destructive"
          data-tone="error"
          data-testid="trusted-files-load-error"
        >
          <AlertTitle>Could not load file decisions</AlertTitle>
          <AlertDescription>{loadError}</AlertDescription>
        </Alert>
      ) : null}

      {actionError ? (
        <Alert
          variant="destructive"
          data-tone="error"
          data-testid="trusted-files-error"
        >
          <AlertTitle>Could not remove the decision</AlertTitle>
          <AlertDescription>{actionError}</AlertDescription>
        </Alert>
      ) : null}

      {rows === null && !loadError ? (
        <p className="text-sm text-muted-foreground" role="status">
          Loading…
        </p>
      ) : null}

      {rows?.length === 0 ? (
        <p
          className="text-sm text-muted-foreground"
          data-testid="trusted-files-empty"
        >
          No decisions yet. Hylla asks the first time you open a file.
        </p>
      ) : null}

      {rows && rows.length > 0 ? (
        <>
          <ul className="flex flex-col gap-2" data-testid="trusted-files-list">
            {rows.map((row) => (
              <li
                key={row.path}
                data-testid="trusted-file-row"
                data-path={row.path}
                data-decision={row.decision}
                className="flex items-center justify-between gap-3 rounded-2xl border border-border/60 bg-card/40 px-4 py-3"
              >
                <div className="flex min-w-0 flex-col gap-1">
                  <span className="font-mono text-[0.75rem] break-all">
                    {row.path}
                  </span>
                  <span className="text-xs text-muted-foreground">
                    <span
                      className={
                        row.decision === "trusted"
                          ? "font-medium text-foreground"
                          : "font-medium text-destructive"
                      }
                    >
                      {FILE_DECISION_LABEL[row.decision]}
                    </span>
                    {" · since "}
                    {since(row.decided_at)}
                  </span>
                </div>
                <Button
                  variant="outline"
                  size="sm"
                  className="shrink-0"
                  disabled={busyPath !== null}
                  aria-label={`Remove decision for ${row.path}`}
                  onClick={() => void remove(row.path)}
                >
                  Remove
                </Button>
              </li>
            ))}
          </ul>
          <p className="text-xs text-muted-foreground">
            Removing a decision means Hylla asks again next time. If a file
            changes, Hylla asks again without this.
          </p>
        </>
      ) : null}
    </div>
  );
}

export function TrustedFoldersSection({ client: injected }: Props = {}) {
  const client = useMemo(() => injected ?? createHyllaClient(), [injected]);
  const [rows, setRows] = useState<TrustedPath[] | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [busyPath, setBusyPath] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const listing = await client.trustList();
      setRows(listing.items);
      setLoadError(null);
    } catch (err) {
      setLoadError(message(err));
    }
  }, [client]);

  useEffect(() => {
    void load();
  }, [load]);

  const remove = async (path: string) => {
    setBusyPath(path);
    setActionError(null);
    try {
      await client.trustRevoke(path);
      await load();
    } catch (err) {
      setActionError(message(err));
    } finally {
      setBusyPath(null);
    }
  };

  return (
    <div className="flex flex-col gap-5" data-testid="trusted-folders">
      <SectionHeader
        title="Trusted folders"
        description="Agents can edit files only in folders you trust."
      />

      {loadError ? (
        <Alert
          variant="destructive"
          data-tone="error"
          data-testid="trusted-folders-load-error"
        >
          <AlertTitle>Could not load trusted folders</AlertTitle>
          <AlertDescription>{loadError}</AlertDescription>
        </Alert>
      ) : null}

      {actionError ? (
        <Alert
          variant="destructive"
          data-tone="error"
          data-testid="trusted-folders-error"
        >
          <AlertTitle>Could not remove the decision</AlertTitle>
          <AlertDescription>{actionError}</AlertDescription>
        </Alert>
      ) : null}

      {rows === null && !loadError ? (
        <p className="text-sm text-muted-foreground" role="status">
          Loading…
        </p>
      ) : null}

      {rows?.length === 0 ? (
        <p
          className="text-sm text-muted-foreground"
          data-testid="trusted-folders-empty"
        >
          No decisions yet. Hylla asks when an agent needs a folder.
        </p>
      ) : null}

      {rows && rows.length > 0 ? (
        <>
          <ul
            className="flex flex-col gap-2"
            data-testid="trusted-folders-list"
          >
            {rows.map((row) => (
              <li
                key={row.path}
                data-testid="trusted-folder-row"
                data-path={row.path}
                data-decision={row.decision}
                className="flex items-center justify-between gap-3 rounded-2xl border border-border/60 bg-card/40 px-4 py-3"
              >
                <div className="flex min-w-0 flex-col gap-1">
                  <span className="font-mono text-[0.75rem] break-all">
                    {row.path}
                  </span>
                  <span className="text-xs text-muted-foreground">
                    <span
                      className={
                        row.decision === "trusted"
                          ? "font-medium text-foreground"
                          : "font-medium text-destructive"
                      }
                    >
                      {DECISION_LABEL[row.decision]}
                    </span>
                    {" · since "}
                    {since(row.decided_at)}
                  </span>
                </div>
                <Button
                  variant="outline"
                  size="sm"
                  className="shrink-0"
                  disabled={busyPath !== null}
                  aria-label={`Remove decision for ${row.path}`}
                  onClick={() => void remove(row.path)}
                >
                  Remove
                </Button>
              </li>
            ))}
          </ul>
          <p className="text-xs text-muted-foreground">
            Removing a decision means Hylla asks again next time.
          </p>
        </>
      ) : null}

      <TrustedFiles client={client} />
    </div>
  );
}
