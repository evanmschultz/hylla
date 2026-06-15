/**
 * DriftPanel — collapsible panel showing manifest-vs-lock dependency drift.
 *
 * This is Hylla's cross-surface vuln JOIN view: findings only appear when
 * joining manifest dep nodes against lock dep nodes — invisible to per-surface
 * analysis. See ports.DriftFinding and App.DriftForArtifact in ui/main.go.
 *
 * Props:
 *   artifactID: () => string — artifact scope (accessor, matches GraphShell signals).
 *   branch: () => string     — branch scope (accessor).
 *
 * Behaviour:
 *   - Toggle button shows/hides the drift findings section.
 *   - On first open, calls loadDrift(artifactID, branch) via createResource.
 *   - Re-fetches when artifactID or branch change while open.
 *   - Renders a table of findings: module, kind BADGE, manifestVersion,
 *     lockVersion columns.
 *   - Empty state: "No dependency drift — manifest and lockfile are in sync."
 *   - Error state: [role=alert][data-tone=error].
 *   - Badge tones per kind:
 *       "version-mismatch" → accent (orange)
 *       "missing-lock"     → error-adjacent (red-ish)
 *       "orphan-lock"      → secondary (muted)
 *
 * CSS tokens from @hylla/stil. Component-scoped <style> only.
 * Zero client JS shipped until the panel is toggled open.
 */

import type { Component } from "solid-js";
import { createResource, createSignal, For, Show } from "solid-js";
import type { DriftFinding } from "../lib/graph-data";
import { loadDrift } from "../lib/graph-data";

// ─── Props ───────────────────────────────────────────────────────────────────

export interface DriftPanelProps {
  /** Accessor returning the current artifact ID. */
  artifactID: () => string;
  /** Accessor returning the current branch. */
  branch: () => string;
}

// ─── Badge helpers ────────────────────────────────────────────────────────────

/** Maps a drift kind to a display label. */
function kindLabel(kind: string): string {
  switch (kind) {
    case "version-mismatch":
      return "version-mismatch";
    case "missing-lock":
      return "missing-lock";
    case "orphan-lock":
      return "orphan-lock";
    default:
      return kind;
  }
}

/** Maps a drift kind to a CSS class for tonal badge styling. */
function kindBadgeClass(kind: string): string {
  switch (kind) {
    case "version-mismatch":
      return "drift-badge drift-badge--mismatch";
    case "missing-lock":
      return "drift-badge drift-badge--missing";
    case "orphan-lock":
      return "drift-badge drift-badge--orphan";
    default:
      return "drift-badge drift-badge--unknown";
  }
}

// ─── Component ───────────────────────────────────────────────────────────────

/**
 * DriftPanel renders the dependency drift cross-surface view.
 * Mount with `client:load` (or inherit from GraphShell island).
 */
const DriftPanel: Component<DriftPanelProps> = (props) => {
  const [open, setOpen] = createSignal(false);

  // Source signal: derive a tuple so createResource re-fetches when either
  // artifactID or branch changes while the panel is open.
  const source = (): [string, string] | false =>
    open() ? [props.artifactID(), props.branch()] : false;

  const [drift] = createResource(
    source,
    async ([artifactID, branch]: [string, string]): Promise<DriftFinding[]> => {
      return loadDrift(artifactID, branch);
    },
  );

  const state = (): "closed" | "loading" | "ready" | "error" => {
    if (!open()) return "closed";
    if (drift.error) return "error";
    if (drift.loading || drift() === undefined) return "loading";
    return "ready";
  };

  return (
    <>
      <style>{`
        .drift-panel {
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
        }

        .drift-panel-toggle {
          display: flex;
          align-items: center;
          gap: var(--space-2, 0.5rem);
          padding: var(--space-2, 0.5rem) var(--space-3, 0.75rem);
          background: var(--bg-surface, #fcfcfc);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          border-radius: var(--radius-2, 6px);
          font-size: var(--text-sm, 0.875rem);
          color: var(--text-secondary, #545862);
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          cursor: pointer;
          width: 100%;
          text-align: left;
        }

        .drift-panel-toggle:focus-visible {
          outline: 2px solid var(--accent, #dd9f57);
          outline-offset: 2px;
        }

        .drift-panel-toggle-icon {
          font-size: 12px;
          line-height: 1;
          transition: transform 120ms ease;
        }

        .drift-panel-toggle-icon--open {
          transform: rotate(90deg);
        }

        .drift-panel-body {
          margin-top: var(--space-3, 0.75rem);
          padding: var(--space-3, 0.75rem);
          background: var(--bg-surface, #fcfcfc);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          border-radius: var(--radius-2, 6px);
        }

        .drift-panel-loading {
          display: flex;
          align-items: center;
          justify-content: center;
          min-height: 60px;
          color: var(--text-secondary, #545862);
          font-size: var(--text-sm, 0.875rem);
        }

        .drift-panel-error {
          padding: var(--space-2, 0.5rem) var(--space-3, 0.75rem);
          background: var(--bg-selected, rgb(221 159 87 / 0.14));
          border: 1px solid var(--accent-soft, rgb(221 159 87 / 0.14));
          border-radius: var(--radius-2, 6px);
          color: var(--accent-pressed, #d39243);
          font-size: var(--text-sm, 0.875rem);
        }

        .drift-panel-empty {
          display: flex;
          align-items: center;
          justify-content: center;
          min-height: 60px;
          color: var(--text-secondary, #545862);
          font-size: var(--text-sm, 0.875rem);
          font-style: italic;
        }

        .drift-table-wrap {
          overflow-x: auto;
        }

        .drift-table {
          width: 100%;
          border-collapse: collapse;
          font-size: var(--text-sm, 0.875rem);
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
        }

        .drift-table th {
          text-align: left;
          padding: var(--space-1, 0.25rem) var(--space-2, 0.5rem);
          font-size: 11px;
          font-family: var(--font-mono, ui-monospace, monospace);
          color: var(--text-tertiary, #6e7280);
          border-bottom: 1px solid var(--border-subtle, rgba(0,0,0,0.08));
          white-space: nowrap;
        }

        .drift-table td {
          padding: var(--space-1, 0.25rem) var(--space-2, 0.5rem);
          border-bottom: 1px solid var(--border-subtle, rgba(0,0,0,0.06));
          vertical-align: top;
          word-break: break-all;
        }

        .drift-table tr:last-child td {
          border-bottom: none;
        }

        .drift-module {
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 12px;
          color: var(--text-primary, #1c1e28);
        }

        .drift-ecosystem {
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 11px;
          color: var(--text-tertiary, #6e7280);
        }

        .drift-version {
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 12px;
          color: var(--text-secondary, #545862);
        }

        .drift-version--empty {
          color: var(--text-tertiary, #6e7280);
          font-style: italic;
        }

        /* Kind badges — tonal variants */
        .drift-badge {
          display: inline-block;
          padding: 1px var(--space-2, 0.5rem);
          border-radius: var(--radius-1, 4px);
          font-size: 11px;
          font-family: var(--font-mono, ui-monospace, monospace);
          font-weight: 500;
          white-space: nowrap;
        }

        /* version-mismatch: accent orange — draws attention without panic */
        .drift-badge--mismatch {
          background: var(--accent-soft, rgb(221 159 87 / 0.14));
          color: var(--accent-pressed, #d39243);
          border: 1px solid var(--accent-soft, rgb(221 159 87 / 0.3));
        }

        /* missing-lock: error-adjacent — module locked but not in manifest */
        .drift-badge--missing {
          background: rgb(220 38 38 / 0.08);
          color: #b91c1c;
          border: 1px solid rgb(220 38 38 / 0.2);
        }

        /* orphan-lock: muted secondary — in lockfile but not in manifest */
        .drift-badge--orphan {
          background: var(--bg-selected, rgba(0,0,0,0.05));
          color: var(--text-secondary, #545862);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.12));
        }

        .drift-badge--unknown {
          background: var(--bg-selected, rgba(0,0,0,0.05));
          color: var(--text-tertiary, #6e7280);
          border: 1px solid var(--border-subtle, rgba(0,0,0,0.1));
        }

        .drift-panel-meta {
          margin-top: var(--space-2, 0.5rem);
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 11px;
          color: var(--text-tertiary, #6e7280);
        }
      `}</style>

      <section class="drift-panel" data-drift-panel aria-labelledby="drift-panel-heading">
        <button
          class="drift-panel-toggle"
          type="button"
          id="drift-panel-heading"
          aria-expanded={open() ? "true" : "false"}
          aria-controls="drift-panel-body"
          onClick={() => setOpen((v) => !v)}
        >
          <span
            class={`drift-panel-toggle-icon${open() ? " drift-panel-toggle-icon--open" : ""}`}
            aria-hidden="true"
          >
            &#9658;
          </span>
          Dependency Drift — manifest vs lockfile
        </button>

        <Show when={open()}>
          <div id="drift-panel-body" class="drift-panel-body">
            <Show when={state() === "loading"}>
              <div class="drift-panel-loading" role="status" aria-busy="true">
                Loading drift findings…
              </div>
            </Show>

            <Show when={state() === "error"}>
              <div class="drift-panel-error" role="alert" data-tone="error">
                Failed to load drift findings: {String(drift.error)}
              </div>
            </Show>

            <Show when={state() === "ready" && drift() !== undefined}>
              {(_) => {
                const findings = drift()!;
                const hasFindings = findings.length > 0;
                return (
                  <>
                    <Show
                      when={hasFindings}
                      fallback={
                        <div class="drift-panel-empty" role="status">
                          No dependency drift — manifest and lockfile are in sync.
                        </div>
                      }
                    >
                      <div class="drift-table-wrap">
                        <table class="drift-table" aria-label="Dependency drift findings">
                          <thead>
                            <tr>
                              <th scope="col">Module</th>
                              <th scope="col">Kind</th>
                              <th scope="col">Manifest</th>
                              <th scope="col">Lock</th>
                            </tr>
                          </thead>
                          <tbody>
                            <For each={findings}>
                              {(finding) => (
                                <tr data-drift-kind={finding.kind}>
                                  <td>
                                    <span class="drift-module">{finding.module}</span>
                                    <br />
                                    <span class="drift-ecosystem">{finding.ecosystem}</span>
                                  </td>
                                  <td>
                                    <span class={kindBadgeClass(finding.kind)}>
                                      {kindLabel(finding.kind)}
                                    </span>
                                  </td>
                                  <td>
                                    <span
                                      class={`drift-version${finding.manifestVersion === "" ? " drift-version--empty" : ""}`}
                                    >
                                      {finding.manifestVersion !== "" ? finding.manifestVersion : "—"}
                                    </span>
                                  </td>
                                  <td>
                                    <span
                                      class={`drift-version${finding.lockVersion === "" ? " drift-version--empty" : ""}`}
                                    >
                                      {finding.lockVersion !== "" ? finding.lockVersion : "—"}
                                    </span>
                                  </td>
                                </tr>
                              )}
                            </For>
                          </tbody>
                        </table>
                      </div>

                      <p class="drift-panel-meta" aria-live="polite">
                        {findings.length} finding{findings.length !== 1 ? "s" : ""}
                      </p>
                    </Show>
                  </>
                );
              }}
            </Show>
          </div>
        </Show>
      </section>
    </>
  );
};

export default DriftPanel;
