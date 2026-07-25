/**
 * Kanban board UI (K8) — the live view over the durable workflow-event log.
 * Mounts from `main.tsx` (kanban.html window); rests entirely on
 * {@link useWorkflowEvents} (K7 poller) + the pure {@link foldBoard}/{@link deriveRuns}
 * projections (K3 board.ts), so the board is REBUILT FROM EVENTS on the FE with
 * zero backend fold state (board.rs:4-6 designed structure).
 *
 * WHY a run selector THEN a per-run board: `step_key` is unique only WITHIN a run
 * (board.rs:114-117), so folding must be pre-scoped to ONE run — the poller's
 * {@link UseWorkflowEvents.boardFor} filters by `run_id` before folding, and this
 * component never folds across runs. Selecting a run re-scopes the fold; it can
 * never bleed another run's cards in.
 *
 * ERROR SURFACE (HYLLA.md §9): a rejected poll (backend unreachable) drives the
 * hook's retained `error`, rendered as a `[role="alert"][data-tone="error"]`
 * banner — never console-only. The poller keeps retrying underneath, so the
 * banner clears itself on the next successful poll without a reload.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Spinner } from "@/components/ui/spinner";
import type { HyllaClient } from "@/lib/hylla";
import { type ReactElement, useEffect, useMemo, useState } from "react";
import { type Column, KANBAN_COLUMNS, type RunStatus } from "./board";
import { useWorkflowEvents } from "./useWorkflowEvents";

/** Short, stable run-id suffix (last 6 chars) — disambiguates duplicate
 * workflow names in the run selector without dumping the full ULID. */
function shortRunId(runId: string): string {
  return runId.length > 6 ? `#${runId.slice(-6)}` : `#${runId}`;
}

/** `HH:MM:SS` local start time from an epoch-ms marker (screen-reader-friendly
 * disambiguator for byte-identical workflow-named runs). Guards a non-finite ts
 * (0/NaN) by omitting the time rather than rendering "Invalid Date". */
function startedAtLabel(startedTsMs: number): string {
  return Number.isFinite(startedTsMs) && startedTsMs > 0
    ? new Date(startedTsMs).toLocaleTimeString()
    : "";
}

/** Human labels for the eight {@link KANBAN_COLUMNS} wire tokens (display only —
 * the `[data-column]` attribute always carries the stable snake_case token). */
const COLUMN_LABELS: Record<Column, string> = {
  backlog: "Backlog",
  ready: "Ready",
  running: "Running",
  blocked: "Blocked",
  waiting_on_human: "Waiting on human",
  failed: "Failed",
  skipped: "Skipped",
  done: "Done",
};

/** Badge variant per run status; `failed` also carries `data-tone="error"` so
 * the error surface is assertable without coupling to the visual variant. */
function statusVariant(
  status: RunStatus,
): "default" | "secondary" | "destructive" | "outline" {
  switch (status) {
    case "failed":
      return "destructive";
    case "completed":
      return "secondary";
    case "cancelled":
      return "outline";
    case "running":
      return "default";
  }
}

/** A run's lifecycle status pill. `data-run-status` = the stable token e2e drives
 * selection by; `data-tone="error"` is set ONLY for `failed` (fail-loud surface). */
function StatusBadge({ status }: { status: RunStatus }): ReactElement {
  return (
    <Badge
      variant={statusVariant(status)}
      data-run-status={status}
      data-tone={status === "failed" ? "error" : undefined}
    >
      {status}
    </Badge>
  );
}

/** One step card: `data-step-key` = the folded step instance; cards in the
 * `failed` column carry `data-tone="error"` (the "last-event tone" surface). */
function StepCard({
  stepKey,
  column,
}: {
  stepKey: string;
  column: Column;
}): ReactElement {
  const failed = column === "failed";
  return (
    <div
      data-step-key={stepKey}
      data-tone={failed ? "error" : undefined}
      className={
        "truncate rounded-md border bg-background px-2 py-1.5 text-xs font-medium " +
        (failed ? "border-destructive/40 text-destructive" : "text-foreground")
      }
      title={stepKey}
    >
      {stepKey}
    </div>
  );
}

/**
 * The kanban board window. Auto-selects the NEWEST run once runs load; the user
 * picks another via the run selector. StrictMode-safe: the auto-select effect
 * only writes when the current selection is absent/stale (idempotent).
 *
 * @param client optional injected FE seam (tests); defaults to the auto-detected
 *   transport (HTTP devserver in a plain browser, Tauri `invoke` in the shell).
 */
export default function KanbanPage({
  client,
}: {
  client?: HyllaClient;
} = {}): ReactElement {
  const { runs, error, loading, boardFor, events } = useWorkflowEvents(client);

  // Newest-first (recency = `lastTsMs`) — the selector lists the freshest run at
  // the top and drives the default selection.
  const sortedRuns = useMemo(
    () => [...runs].sort((a, b) => b.lastTsMs - a.lastTsMs),
    [runs],
  );

  const [selectedRunId, setSelectedRunId] = useState<string | null>(null);
  // Auto-select the newest run when nothing valid is selected (first load, or the
  // prior selection aged out of the window). Idempotent → StrictMode-safe.
  useEffect(() => {
    if (sortedRuns.length === 0) return;
    if (
      selectedRunId === null ||
      !sortedRuns.some((r) => r.runId === selectedRunId)
    ) {
      setSelectedRunId(sortedRuns[0].runId);
    }
  }, [sortedRuns, selectedRunId]);

  const selectedRun = sortedRuns.find((r) => r.runId === selectedRunId) ?? null;

  // Fold the SELECTED run's slice only (never cross-run). `boardFor` closes over
  // the latest React event snapshot and changes identity when that snapshot
  // changes, so it is the board memo's single feed invalidation dependency.
  const board = useMemo(
    () => (selectedRun ? boardFor(selectedRun.runId) : null),
    [selectedRun, boardFor],
  );

  // step_key → column, regrouped column → step_keys for column rendering.
  const cardsByColumn = useMemo(() => {
    const byCol = new Map<Column, string[]>();
    if (board) {
      for (const [stepKey, col] of board.columns) {
        const arr = byCol.get(col) ?? [];
        arr.push(stepKey);
        byCol.set(col, arr);
      }
    }
    return byCol;
  }, [board]);

  const hasCards = board !== null && board.columns.size > 0;

  return (
    <main className="flex min-h-dvh flex-col gap-4 overflow-x-hidden p-4 md:p-6">
      <header className="flex flex-wrap items-center gap-3">
        <h1 className="text-2xl font-semibold tracking-tight">Kanban</h1>
        {sortedRuns.length > 0 && (
          <>
            <Select
              value={selectedRunId ?? undefined}
              onValueChange={setSelectedRunId}
            >
              <SelectTrigger
                aria-label="Select run"
                className="w-full sm:w-80"
                data-testid="kanban-run-select"
              >
                <SelectValue placeholder="Select a run" />
              </SelectTrigger>
              <SelectContent>
                {sortedRuns.map((run) => {
                  const started = startedAtLabel(run.startedTsMs);
                  return (
                    <SelectItem
                      key={run.runId}
                      value={run.runId}
                      data-run-status={run.status}
                    >
                      <span className="mr-2">{run.workflow ?? run.runId}</span>
                      {run.workflow !== null && (
                        <span className="mr-2 font-mono text-muted-foreground">
                          {shortRunId(run.runId)}
                        </span>
                      )}
                      <span className="mr-2 text-muted-foreground">
                        {run.status}
                      </span>
                      {started !== "" && (
                        <span className="text-muted-foreground">{started}</span>
                      )}
                    </SelectItem>
                  );
                })}
              </SelectContent>
            </Select>
            {selectedRun && <StatusBadge status={selectedRun.status} />}
          </>
        )}
      </header>

      {error !== null && (
        <Alert
          variant="destructive"
          data-tone="error"
          data-testid="kanban-error"
        >
          <AlertTitle>Workflow feed unavailable</AlertTitle>
          <AlertDescription>{error} — retrying…</AlertDescription>
        </Alert>
      )}

      {loading && sortedRuns.length === 0 && error === null && (
        <div
          className="flex flex-1 items-center justify-center"
          role="status"
          aria-label="Loading runs"
        >
          <Spinner className="size-6" />
        </div>
      )}

      {!loading && sortedRuns.length === 0 && error === null && (
        <p className="text-muted-foreground" data-testid="kanban-empty">
          No workflow runs yet.
        </p>
      )}

      {sortedRuns.length > 0 && (
        <div
          className="flex min-h-0 flex-1 flex-col gap-3"
          data-testid="kanban-board"
        >
          {/* Horizontal scroll-snap column strip: one-peek at 375, ~2-visible at
              768, fixed-width all-8-with-overflow at 1280. The strip owns the
              overflow so the page body never grows a horizontal scrollbar. */}
          <div className="flex min-h-0 flex-1 snap-x snap-mandatory gap-3 overflow-x-auto pb-2">
            {KANBAN_COLUMNS.map((col) => {
              const cards = cardsByColumn.get(col) ?? [];
              return (
                <section
                  key={col}
                  data-column={col}
                  aria-label={COLUMN_LABELS[col]}
                  className="flex w-[78vw] shrink-0 snap-start flex-col gap-2 rounded-lg border bg-card/40 p-2 md:w-[44%] xl:w-56"
                >
                  <div className="flex items-center justify-between px-1">
                    <span className="text-sm font-medium">
                      {COLUMN_LABELS[col]}
                    </span>
                    <Badge
                      variant="outline"
                      data-testid={`kanban-count-${col}`}
                    >
                      {cards.length}
                    </Badge>
                  </div>
                  <div className="flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto">
                    {cards.map((stepKey) => (
                      <StepCard key={stepKey} stepKey={stepKey} column={col} />
                    ))}
                  </div>
                </section>
              );
            })}
          </div>

          {!hasCards && (
            <p className="text-muted-foreground" data-testid="kanban-guidance">
              This run has no placed steps yet — the board fills as lifecycle
              events arrive.
            </p>
          )}

          <footer
            className="text-xs text-muted-foreground"
            data-testid="kanban-footer"
          >
            events: {events.length} · runs: {sortedRuns.length}
            {board && <> · run version: {board.version}</>}
          </footer>
        </div>
      )}
    </main>
  );
}
