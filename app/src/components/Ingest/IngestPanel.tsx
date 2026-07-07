import type { JSX } from "solid-js";
import { For, Show, createSignal, onCleanup } from "solid-js";
import { api } from "../../api/client";
import type { IngestStatus } from "../../api/types";
import { subscribeIngestEvents } from "../../lib/events";
import { Alert } from "../../ui/Alert";
import { Button } from "../../ui/Button";
import { Input } from "../../ui/Input";
import { Panel } from "../../ui/Panel";
import "./IngestPanel.css";

function statusLabel(status: IngestStatus): string {
  switch (status.state) {
    case "queued":
      return "Queued";
    case "running":
      return "Running";
    case "completed":
      return "Completed";
    case "failed":
      return "Failed";
  }
}

/**
 * Ingest start/progress/cancel over `POST /ingest` +
 * `GET /ingest/{run_id}/events` (SSE), the "ingest start/progress via SSE
 * from the devserver" half of `docs/MVP_BUILD_PLAN.md` U7.5's acceptance
 * line.
 *
 * "Cancel" is CLIENT-SIDE ONLY: `hylla_fe_api::FeApi` has no
 * cancel-a-running-ingest method, and `LiveFeApi::ingest_start` currently
 * runs the whole ingest synchronously server-side before returning a run
 * id, so there is no in-flight server work a browser click could actually
 * stop. Clicking Cancel here just stops listening to this run's SSE
 * stream — it does not abort the ingest itself. See
 * `src/lib/events.ts`'s doc for why the SSE payload can also be empty on
 * a failed run.
 */
export function IngestPanel(): JSX.Element {
  const [repo, setRepo] = createSignal("");
  const [artifactId, setArtifactId] = createSignal("");
  const [branch, setBranch] = createSignal("main");
  const [version, setVersion] = createSignal("1");

  const [submitting, setSubmitting] = createSignal(false);
  const [runId, setRunId] = createSignal<string | null>(null);
  const [events, setEvents] = createSignal<IngestStatus[]>([]);
  const [errorMessage, setErrorMessage] = createSignal<string | null>(null);
  const [cancelled, setCancelled] = createSignal(false);

  let unsubscribe: (() => void) | null = null;

  function stopListening() {
    unsubscribe?.();
    unsubscribe = null;
  }

  onCleanup(stopListening);

  async function handleSubmit(e: Event) {
    e.preventDefault();
    stopListening();
    setErrorMessage(null);
    setEvents([]);
    setCancelled(false);
    setRunId(null);
    setSubmitting(true);

    try {
      const id = await api.startIngest({
        repo: repo(),
        artifact: { artifact_id: artifactId(), branch: branch() },
        version: Number(version()),
      });
      setRunId(id);
      unsubscribe = subscribeIngestEvents(id, {
        onStatus: (status) => {
          setEvents((prev) => [...prev, status]);
          if (status.state === "completed" || status.state === "failed") {
            setSubmitting(false);
          }
        },
        onError: (message) => {
          setErrorMessage(message);
          setSubmitting(false);
        },
      });
    } catch (cause) {
      setErrorMessage(
        cause instanceof Error ? cause.message : String(cause),
      );
      setSubmitting(false);
    }
  }

  function handleCancel() {
    stopListening();
    setCancelled(true);
    setSubmitting(false);
  }

  const latest = () => events()[events().length - 1] ?? null;

  return (
    <section data-testid="ingest-panel" aria-label="Ingest">
      <h1>Ingest</h1>
      <form class="hy-ingest__form" onSubmit={(e) => void handleSubmit(e)}>
        <Input
          type="text"
          aria-label="Repo path"
          placeholder="/absolute/path/to/repo"
          value={repo()}
          onInput={(e) => setRepo(e.currentTarget.value)}
          required
        />
        <Input
          type="text"
          aria-label="Artifact ID"
          placeholder="github.com/org/repo"
          value={artifactId()}
          onInput={(e) => setArtifactId(e.currentTarget.value)}
          required
        />
        <Input
          type="text"
          aria-label="Branch"
          value={branch()}
          onInput={(e) => setBranch(e.currentTarget.value)}
          required
        />
        <Input
          type="number"
          aria-label="Version"
          min="1"
          value={version()}
          onInput={(e) => setVersion(e.currentTarget.value)}
          required
        />
        <div class="hy-ingest__actions">
          <Button type="submit" disabled={submitting()}>
            Start Ingest
          </Button>
          <Button
            type="button"
            variant="secondary"
            disabled={!submitting()}
            onClick={handleCancel}
          >
            Cancel
          </Button>
        </div>
      </form>

      <Show when={errorMessage()}>
        <Alert>Ingest failed: {errorMessage()}</Alert>
      </Show>

      <Show when={cancelled()}>
        <p class="hy-ingest__note">
          Stopped listening for progress (the server-side run is not
          cancellable and may still be completing).
        </p>
      </Show>

      <Show when={runId()}>
        <Panel class="hy-ingest__status" data-testid="ingest-status">
          <p>
            Run <code>{runId()}</code>:{" "}
            <strong data-testid="ingest-current-state">
              {latest() ? statusLabel(latest()!) : "Queued"}
            </strong>
          </p>
          <ul class="hy-ingest__events" data-testid="ingest-events">
            <For each={events()}>
              {(status) => <li>{statusLabel(status)}</li>}
            </For>
          </ul>
          <Show when={latest()?.state === "completed"}>
            {(() => {
              const summary = latest() as Extract<
                IngestStatus,
                { state: "completed" }
              >;
              return (
                <dl class="hy-ingest__summary" data-testid="ingest-summary">
                  <dt>Files walked</dt>
                  <dd>{summary.files_walked}</dd>
                  <dt>Files ingested</dt>
                  <dd>{summary.files_ingested}</dd>
                  <dt>Files skipped</dt>
                  <dd>{summary.files_skipped}</dd>
                  <dt>Nodes written</dt>
                  <dd data-testid="ingest-nodes-written">
                    {summary.nodes_written}
                  </dd>
                  <dt>Edges written</dt>
                  <dd>{summary.edges_written}</dd>
                </dl>
              );
            })()}
          </Show>
        </Panel>
      </Show>
    </section>
  );
}
