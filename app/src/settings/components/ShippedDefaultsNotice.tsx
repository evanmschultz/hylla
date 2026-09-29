/**
 * Says when a settings row the user edited no longer matches what this release
 * ships, and offers the new default. Silent when every row matches.
 *
 * Short first, detail on request (Rule Zero): one line and a Review button;
 * only the fields that differ are shown, each as "Your edit" beside "New
 * default". Taking the default asks once, because it replaces the user's edit.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  createHyllaClient,
  HyllaClientError,
  type HyllaClient,
  type ShippedDifference,
} from "@/lib/hylla";
import {
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
} from "react";

/** Plain names for the seeded tables; an unknown one shows as stored. */
const SET_LABEL: Record<string, string> = {
  lsp_servers: "Language server",
  harness_profiles: "Harness",
  agent_routes: "Agent route",
  workflow_composites: "Workflow step",
};

function message(e: unknown): string {
  return e instanceof HyllaClientError || e instanceof Error
    ? e.message
    : String(e);
}

function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

/** One changed field: its name and the two values, already rendered. */
export type FieldChange = { field: string; yours: string; shipped: string };

/**
 * The fields that differ, top level only. A value that is not an object is
 * compared whole, under the field name `value`.
 */
export function changedFields(yours: unknown, shipped: unknown): FieldChange[] {
  const show = (v: unknown) =>
    v === undefined ? "not set" : JSON.stringify(v, null, 2);
  if (!isRecord(yours) || !isRecord(shipped)) {
    return JSON.stringify(yours) === JSON.stringify(shipped)
      ? []
      : [{ field: "value", yours: show(yours), shipped: show(shipped) }];
  }
  const fields = [
    ...new Set([...Object.keys(yours), ...Object.keys(shipped)]),
  ].sort();
  return fields
    .filter((f) => JSON.stringify(yours[f]) !== JSON.stringify(shipped[f]))
    .map((f) => ({
      field: f,
      yours: show(yours[f]),
      shipped: show(shipped[f]),
    }));
}

export function ShippedDefaultsNotice({
  client: injected,
}: {
  client?: HyllaClient;
}) {
  const client = useMemo(() => injected ?? createHyllaClient(), [injected]);
  const [rows, setRows] = useState<ShippedDifference[] | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [open, setOpen] = useState(false);
  const listId = useId();

  const reload = useCallback(async () => {
    try {
      setRows(await client.shippedDifferences());
      setLoadError(null);
    } catch (e) {
      setLoadError(message(e));
    }
  }, [client]);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const got = await client.shippedDifferences();
        if (!cancelled) {
          setRows(got);
          setLoadError(null);
        }
      } catch (e) {
        if (!cancelled) setLoadError(message(e));
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [client]);

  if (loadError !== null) {
    return (
      <Alert variant="destructive" data-tone="error" className="mb-4">
        <AlertTitle>
          Could not compare your settings with the defaults
        </AlertTitle>
        <AlertDescription>{loadError}</AlertDescription>
      </Alert>
    );
  }
  if (rows === null || rows.length === 0) return null;

  const count = rows.length;
  return (
    <section
      aria-label="Settings that differ from the new defaults"
      className="mb-4 rounded-2xl border border-amber-500/40 bg-amber-500/5 px-4 py-3 text-sm"
    >
      <div className="flex items-center justify-between gap-3">
        <p className="font-medium">
          {count} {count === 1 ? "setting differs" : "settings differ"} from the
          new defaults
        </p>
        <Button
          variant="outline"
          size="sm"
          aria-expanded={open}
          aria-controls={listId}
          onClick={() => setOpen((o) => !o)}
        >
          Review
        </Button>
      </div>
      {open ? (
        <ul id={listId} className="mt-3 flex flex-col gap-3">
          {rows.map((row) => (
            <DifferenceRow
              key={row.id}
              row={row}
              client={client}
              onReset={reload}
            />
          ))}
        </ul>
      ) : null}
    </section>
  );
}

function DifferenceRow({
  row,
  client,
  onReset,
}: {
  row: ShippedDifference;
  client: HyllaClient;
  onReset: () => Promise<void>;
}) {
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const changes = changedFields(row.yours, row.shipped);
  const label = SET_LABEL[row.set] ?? row.set;
  // The pressed button unmounts on each switch, so focus follows to its
  // counterpart instead of falling to the page; the safe choice gets it first.
  const keepRef = useRef<HTMLButtonElement>(null);
  const offerRef = useRef<HTMLButtonElement>(null);
  const asked = useRef(false);
  useEffect(() => {
    if (confirming) {
      asked.current = true;
      keepRef.current?.focus();
    } else if (asked.current) {
      offerRef.current?.focus();
    }
  }, [confirming]);

  async function reset() {
    setBusy(true);
    try {
      await client.shippedReset(row.id);
      setError(null);
      await onReset();
    } catch (e) {
      setError(message(e));
      setBusy(false);
    }
  }

  return (
    <li className="rounded-xl border border-border/60 bg-card px-3 py-2.5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p>
          <span className="font-medium">{row.key}</span>
          <span className="text-muted-foreground"> · {label}</span>
        </p>
        {confirming ? (
          <div className="flex items-center gap-2">
            <span className="text-muted-foreground">Replace your edit?</span>
            <Button size="sm" disabled={busy} onClick={() => void reset()}>
              Replace
            </Button>
            <Button
              ref={keepRef}
              size="sm"
              variant="ghost"
              disabled={busy}
              onClick={() => setConfirming(false)}
            >
              Keep mine
            </Button>
          </div>
        ) : (
          <Button
            ref={offerRef}
            size="sm"
            variant="outline"
            onClick={() => setConfirming(true)}
          >
            Use new default
          </Button>
        )}
      </div>
      <dl className="mt-2 flex flex-col gap-2">
        {changes.map((c) => (
          <div key={c.field}>
            <dt className="font-mono text-xs text-muted-foreground">
              {c.field}
            </dt>
            <dd className="mt-1 grid gap-2 sm:grid-cols-2">
              <Value title="Your edit" text={c.yours} />
              <Value title="New default" text={c.shipped} />
            </dd>
          </div>
        ))}
      </dl>
      {error !== null ? (
        <Alert variant="destructive" data-tone="error" className="mt-2">
          <AlertTitle>Could not reset {row.key}</AlertTitle>
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      ) : null}
    </li>
  );
}

function Value({ title, text }: { title: string; text: string }) {
  return (
    <div className="min-w-0">
      <p className="text-xs font-medium">{title}</p>
      <pre className="mt-0.5 max-h-40 overflow-auto rounded-md bg-muted/50 px-2 py-1 font-mono text-xs whitespace-pre-wrap break-words">
        {text}
      </pre>
    </div>
  );
}
