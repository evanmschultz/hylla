import type { JSX } from "solid-js";
import { For, Show, createResource, createSignal } from "solid-js";
import { api } from "../../api/client";
import type { ArtifactSummary } from "../../api/types";
import { Alert } from "../../ui/Alert";
import { Panel } from "../../ui/Panel";
import "./CoverageView.css";

async function fetchArtifacts() {
  return api.listArtifacts();
}

function artifactKey(a: ArtifactSummary): string {
  return `${a.artifact.artifact_id}@${a.artifact.branch}`;
}

async function fetchCoverage(selected: ArtifactSummary | undefined) {
  if (!selected) {
    return null;
  }
  return api.enrichmentCoverage(selected.artifact);
}

/**
 * Enrichment (bottom-up summary) coverage per artifact, over
 * `GET /enrichment_coverage` — the "enrichment-coverage view" half of
 * `docs/MVP_BUILD_PLAN.md` U7.5's acceptance line.
 *
 * `hylla_fe_api::dto::EnrichmentCoverage` carries `total_nodes` /
 * `summarized_nodes` / `coverage_ratio` only — it has no `ineligible`
 * count (`hylla_enrich`'s eligibility policy is not consulted by this
 * projection; see the DTO's own doc comment). Per this unit's acceptance
 * line ("summarized/pending/ineligible per artifact") the view still
 * renders an explicit "Ineligible" bucket rather than omitting the
 * concept entirely: it derives `pending` as `total_nodes -
 * summarized_nodes` and renders `ineligible` as a fixed `0` with a note
 * explaining that the current `FeApi` surface does not track an
 * eligibility-policy-filtered count, so every not-yet-summarized node is
 * folded into "Pending" above.
 */
export function CoverageView(): JSX.Element {
  const [artifacts] = createResource(fetchArtifacts);
  const [selectedKey, setSelectedKey] = createSignal<string | null>(null);

  const selected = () =>
    (artifacts() ?? []).find((a) => artifactKey(a) === selectedKey());

  const [coverage] = createResource(selected, fetchCoverage);

  return (
    <section data-testid="coverage-view" aria-label="Coverage">
      <h1>Enrichment Coverage</h1>

      <Show when={artifacts.state === "ready" || artifacts.state === "errored"}>
        <Show when={artifacts.error}>
          <Alert>
            Failed to load artifacts:{" "}
            {(artifacts.error as Error).message}
          </Alert>
        </Show>
        <Show when={!artifacts.error}>
          <Show
            when={(artifacts() ?? []).length > 0}
            fallback={<p>No artifacts ingested yet.</p>}
          >
            <label class="hy-coverage__picker-label">
              Artifact
              <select
                class="hy-coverage__picker"
                aria-label="Artifact"
                value={selectedKey() ?? ""}
                onChange={(e) => setSelectedKey(e.currentTarget.value || null)}
              >
                <option value="">Select an artifact...</option>
                <For each={artifacts()}>
                  {(row) => (
                    <option value={artifactKey(row)}>
                      {row.meta.display_name} ({artifactKey(row)})
                    </option>
                  )}
                </For>
              </select>
            </label>
          </Show>
        </Show>
      </Show>

      <Show when={selectedKey()}>
        <Show
          when={coverage.state === "ready" || coverage.state === "errored"}
        >
          <Show when={coverage.error}>
            <Alert>
              Failed to load coverage: {(coverage.error as Error).message}
            </Alert>
          </Show>
          <Show when={!coverage.error && coverage()}>
            {(row) => (
              <Panel class="hy-coverage__panel" data-testid="coverage-panel">
                <dl class="hy-coverage__stats">
                  <dt>Summarized</dt>
                  <dd data-testid="coverage-summarized">
                    {row().summarized_nodes}
                  </dd>
                  <dt>Pending</dt>
                  <dd data-testid="coverage-pending">
                    {row().total_nodes - row().summarized_nodes}
                  </dd>
                  <dt>Ineligible</dt>
                  <dd data-testid="coverage-ineligible">0</dd>
                  <dt>Total nodes</dt>
                  <dd data-testid="coverage-total">{row().total_nodes}</dd>
                  <dt>Coverage</dt>
                  <dd data-testid="coverage-ratio">
                    {(row().coverage_ratio * 100).toFixed(1)}%
                  </dd>
                </dl>
                <p class="hy-coverage__note">
                  "Ineligible" is not tracked by the current enrichment
                  coverage API, so it is always shown as 0 — every node not
                  yet summarized is counted as "Pending" above instead.
                </p>
              </Panel>
            )}
          </Show>
        </Show>
      </Show>
    </section>
  );
}
