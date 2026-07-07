import type { JSX } from "solid-js";
import { For, Show, createResource } from "solid-js";
import { api } from "../api/client";
import { Alert } from "../ui/Alert";
import { Panel } from "../ui/Panel";
import { Tag } from "../ui/Tag";
import "./ArtifactList.css";

async function fetchArtifacts() {
  return api.listArtifacts();
}

/** Lists every artifact `hylla-fe-api` storage tracks, over the real
 * `/artifacts` endpoint. This is a plain client-side Vite SPA (no SSR), so
 * `createResource` fires directly rather than gating on `isServer`. */
export function ArtifactList(): JSX.Element {
  const [artifacts] = createResource(fetchArtifacts);

  return (
    <section data-testid="artifact-list" aria-label="Artifacts">
      <h1>Artifacts</h1>
      <Show when={artifacts.state === "ready" || artifacts.state === "errored"}>
        <Show when={artifacts.error}>
          <Alert>
            Failed to load artifacts: {(artifacts.error as Error).message}
          </Alert>
        </Show>
        <Show when={!artifacts.error}>
          <Show
            when={(artifacts() ?? []).length > 0}
            fallback={<p>No artifacts ingested yet.</p>}
          >
            <ul class="hy-artifact-list">
              <For each={artifacts()}>
                {(row) => (
                  <li>
                    <Panel class="hy-artifact-list__row">
                      <div class="hy-artifact-list__identity">
                        <strong>{row.meta.display_name}</strong>
                        <span class="hy-artifact-list__ref">
                          {row.artifact.artifact_id}@{row.artifact.branch}
                        </span>
                      </div>
                      <Tag tone="accent">v{row.meta.latest_version}</Tag>
                    </Panel>
                  </li>
                )}
              </For>
            </ul>
          </Show>
        </Show>
      </Show>
    </section>
  );
}
