import type { JSX } from "solid-js";
import { Show, createSignal } from "solid-js";
import { api } from "../../api/client";
import type { IngestSummary } from "../../api/types";
import { Alert } from "../../ui/Alert";
import { Button } from "../../ui/Button";
import { Input } from "../../ui/Input";
import { Panel } from "../../ui/Panel";
import "./IngestPanel.css";

/**
 * Ingest over `POST /ingest` (U7: SYNCHRONOUS — the request resolves with
 * the terminal `IngestSummary` once the batch has landed server-side).
 *
 * The fake-async run-handle + SSE-progress machinery is deleted: there is
 * no run id to poll, no `Queued`/`Running` interim states, and no
 * client-side cancel (there never was in-flight cancellable server work).
 * `submitting()` gates the button for the single request's duration; the
 * summary or an error alert renders on resolution.
 */
export function IngestPanel(): JSX.Element {
  const [repo, setRepo] = createSignal("");
  const [artifactId, setArtifactId] = createSignal("");
  const [branch, setBranch] = createSignal("main");
  const [version, setVersion] = createSignal("1");

  const [submitting, setSubmitting] = createSignal(false);
  const [summary, setSummary] = createSignal<IngestSummary | null>(null);
  const [errorMessage, setErrorMessage] = createSignal<string | null>(null);

  async function handleSubmit(e: Event) {
    e.preventDefault();
    setErrorMessage(null);
    setSummary(null);
    setSubmitting(true);

    try {
      const result = await api.startIngest({
        repo: repo(),
        artifact: { artifact_id: artifactId(), branch: branch() },
        version: Number(version()),
      });
      setSummary(result);
    } catch (cause) {
      setErrorMessage(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setSubmitting(false);
    }
  }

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
        </div>
      </form>

      <Show when={errorMessage()}>
        <Alert>Ingest failed: {errorMessage()}</Alert>
      </Show>

      <Show when={summary()}>
        {(result) => (
          <Panel class="hy-ingest__status" data-testid="ingest-status">
            <p>
              <strong data-testid="ingest-current-state">Completed</strong>
            </p>
            <dl class="hy-ingest__summary" data-testid="ingest-summary">
              <dt>Files walked</dt>
              <dd>{result().files_walked}</dd>
              <dt>Files ingested</dt>
              <dd>{result().files_ingested}</dd>
              <dt>Files skipped</dt>
              <dd>{result().files_skipped}</dd>
              <dt>Nodes written</dt>
              <dd data-testid="ingest-nodes-written">
                {result().nodes_written}
              </dd>
              <dt>Edges written</dt>
              <dd>{result().edges_written}</dd>
            </dl>
          </Panel>
        )}
      </Show>
    </section>
  );
}
