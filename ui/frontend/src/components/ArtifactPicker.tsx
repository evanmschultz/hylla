/**
 * ArtifactPicker — dropdown that lists all ingested artifacts and rebinds
 * the active artifactID/branch when the user picks one.
 *
 * Props:
 *   onSelect: (artifactID: string, branch: string) => void — called on change.
 *
 * Behaviour:
 *   - Calls loadArtifacts() on mount (SSR-safe, gated on mounted signal).
 *   - Renders a native <select> with one <option> per artifact.
 *   - Loading/error states with appropriate ARIA attributes.
 *
 * CSS tokens from @hylla/stil. Component-scoped <style> only.
 */

import type { Component } from "solid-js";
import { createResource, createSignal, onMount, For, Show } from "solid-js";
import type { ArtifactSummary } from "../lib/graph-data";
import { loadArtifacts } from "../lib/graph-data";

// ─── Props ───────────────────────────────────────────────────────────────────

export interface ArtifactPickerProps {
  /** Called when the user selects an artifact. */
  onSelect: (artifactID: string, branch: string) => void;
  /**
   * Optional controlled value (`"<artifactID>@@@<branch>"`) so the dropdown
   * reflects a scope chosen elsewhere (e.g. a query-param preselect from an
   * inbound Artifacts-page link). When it matches no option the select falls
   * back to the browser default (first option); scopes outside the artifact
   * list — such as the corpus concept scope — simply leave nothing selected.
   */
  selected?: string;
}

// ─── Component ───────────────────────────────────────────────────────────────

/**
 * ArtifactPicker loads all ingested artifacts and presents a dropdown.
 * Mount with `client:load` from graphs.astro.
 */
const ArtifactPicker: Component<ArtifactPickerProps> = (props) => {
  const [mounted, setMounted] = createSignal(false);
  onMount(() => setMounted(true));

  const [artifacts] = createResource(mounted, loadArtifacts);

  const state = (): "loading" | "ready" | "error" => {
    if (artifacts.error) return "error";
    if (artifacts.loading || !artifacts()) return "loading";
    return "ready";
  };

  function handleChange(e: Event): void {
    const select = e.target as HTMLSelectElement;
    const [artifactID, branch] = (select.value ?? "").split("@@@");
    if (artifactID && branch) {
      props.onSelect(artifactID, branch);
    }
  }

  function optionValue(a: ArtifactSummary): string {
    return `${a.artifactID}@@@${a.branch}`;
  }

  return (
    <>
      <style>{`
        .artifact-picker-wrap {
          display: flex;
          flex-direction: column;
          gap: var(--space-1, 0.25rem);
        }

        .artifact-picker-label {
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 11px;
          color: var(--text-tertiary, #6e7280);
          text-transform: uppercase;
          letter-spacing: 0.05em;
        }

        .artifact-picker-select {
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          font-size: var(--text-sm, 0.875rem);
          color: var(--text-primary, #1c1e28);
          background: var(--bg-surface, #fcfcfc);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          border-radius: var(--radius-2, 6px);
          padding: var(--space-1, 0.25rem) var(--space-3, 0.75rem);
          min-width: 200px;
          cursor: pointer;
        }

        .artifact-picker-select:focus-visible {
          outline: 2px solid var(--accent, #dd9f57);
          outline-offset: 2px;
        }

        .artifact-picker-loading {
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          font-size: var(--text-sm, 0.875rem);
          color: var(--text-secondary, #545862);
        }

        .artifact-picker-error {
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          font-size: var(--text-sm, 0.875rem);
          color: var(--accent-pressed, #d39243);
        }
      `}</style>

      <div class="artifact-picker-wrap" data-artifact-picker>
        <label class="artifact-picker-label" for="artifact-picker-select">
          Artifact
        </label>

        <Show
          when={state() === "ready" && artifacts()}
          fallback={
            <Show
              when={state() === "error"}
              fallback={
                <span class="artifact-picker-loading" role="status" aria-busy="true">
                  Loading artifacts…
                </span>
              }
            >
              <span class="artifact-picker-error" role="alert" data-tone="error">
                Failed to load artifacts: {String(artifacts.error)}
              </span>
            </Show>
          }
        >
          {(list) => (
            <select
              id="artifact-picker-select"
              class="artifact-picker-select"
              aria-label="Select artifact to explore"
              value={props.selected ?? ""}
              onChange={handleChange}
            >
              <For each={list() as ArtifactSummary[]}>
                {(a) => (
                  <option value={optionValue(a)}>
                    {a.artifactID}@{a.branch}
                  </option>
                )}
              </For>
            </select>
          )}
        </Show>
      </div>
    </>
  );
};

export default ArtifactPicker;
