/**
 * SettingsPanelForm — pure UI shell for Hylla settings configuration.
 *
 * This is a mock/default-driven Solid SFC with no persistence, no Wails IPC
 * calls, and no service imports. It holds local client state ONLY for
 * controlled inputs, toggles, and unsaved-preview behavior. There is no save
 * side effect — the Save button is present but disabled until the underlying
 * domain adapters (DGraph, fantasy providers, ingestion) land in later drops.
 *
 * Island justification: `createSignal` is required for controlled inputs and
 * the unsaved-changes guard (Save becomes enabled when any field diverges from
 * its default). This island has genuine client-side state; it is not a
 * decoration-only component.
 *
 * Layout: CSS Grid label/control rhythm with `@container` named context
 * (`settings-form / inline-size`). At narrow widths labels stack above
 * controls; at ≥480px a two-column label/control row emerges. A standard
 * `@media` fallback covers environments that don't support container queries.
 *
 * Accessibility: every input has an explicit `<label htmlFor>`, toggles use
 * `<input type="checkbox">` semantics, grouped options use `<fieldset>` +
 * `<legend>`, and the form carries `aria-label="Settings"`. Focus rings use
 * the `--focus-ring` token from @hylla/stil.
 *
 * Usage (from settings.astro, after 18_4 wires it):
 *   import SettingsPanelForm from "../components/SettingsPanelForm";
 *   <SettingsPanelForm client:load />
 */

import { createMemo, createSignal } from "solid-js";

// ─── Default values (mock / placeholder) ───────────────────────────────────
// These stand in for real configuration until the domain adapters land.
// All values are intentionally non-sensitive placeholder strings.

const DEFAULTS = {
  // DGraph connection
  dgraphEndpoint: "localhost:9080",
  dgraphPoolSize: 4,
  dgraphTls: false,

  // LLM providers
  llmProvider: "openai",
  llmApiKey: "",
  llmModel: "gpt-4o",

  // Ingestion mode
  ingestionEnrichment: "full_enrichment",
  ingestionOverridePerArtifact: false,
} as const;

type Defaults = typeof DEFAULTS;

// ─── Component ──────────────────────────────────────────────────────────────

export default function SettingsPanelForm() {
  // DGraph signals
  const [dgraphEndpoint, setDgraphEndpoint] = createSignal<string>(
    DEFAULTS.dgraphEndpoint,
  );
  const [dgraphPoolSize, setDgraphPoolSize] = createSignal<number>(
    DEFAULTS.dgraphPoolSize,
  );
  const [dgraphTls, setDgraphTls] = createSignal<boolean>(
    DEFAULTS.dgraphTls,
  );

  // LLM provider signals
  const [llmProvider, setLlmProvider] = createSignal<string>(
    DEFAULTS.llmProvider,
  );
  const [llmApiKey, setLlmApiKey] = createSignal<string>(DEFAULTS.llmApiKey);
  const [llmModel, setLlmModel] = createSignal<string>(DEFAULTS.llmModel);

  // Ingestion signals
  const [ingestionEnrichment, setIngestionEnrichment] = createSignal<string>(
    DEFAULTS.ingestionEnrichment,
  );
  const [ingestionOverride, setIngestionOverride] = createSignal<boolean>(
    DEFAULTS.ingestionOverridePerArtifact,
  );

  // Unsaved-changes guard — Save is enabled only when at least one field
  // diverges from its default value. Prevents accidental no-op saves and
  // makes the non-functional state explicit when values match defaults.
  const hasChanges = createMemo<boolean>(() => {
    const d: Defaults = DEFAULTS;
    return (
      dgraphEndpoint() !== d.dgraphEndpoint ||
      dgraphPoolSize() !== d.dgraphPoolSize ||
      dgraphTls() !== d.dgraphTls ||
      llmProvider() !== d.llmProvider ||
      llmApiKey() !== d.llmApiKey ||
      llmModel() !== d.llmModel ||
      ingestionEnrichment() !== d.ingestionEnrichment ||
      ingestionOverride() !== d.ingestionOverridePerArtifact
    );
  });

  function handleReset() {
    setDgraphEndpoint(DEFAULTS.dgraphEndpoint);
    setDgraphPoolSize(DEFAULTS.dgraphPoolSize);
    setDgraphTls(DEFAULTS.dgraphTls);
    setLlmProvider(DEFAULTS.llmProvider);
    setLlmApiKey(DEFAULTS.llmApiKey);
    setLlmModel(DEFAULTS.llmModel);
    setIngestionEnrichment(DEFAULTS.ingestionEnrichment);
    setIngestionOverride(DEFAULTS.ingestionOverridePerArtifact);
  }

  // Save handler stub — no persistence until domain adapters land.
  // The button is disabled when hasChanges() is false; this handler only
  // fires when changes are present but still performs no network call,
  // matching the no-save-side-effect AC.
  function handleSave(e: MouseEvent) {
    e.preventDefault();
    // Intentional no-op: persistence lands with the domain adapter drops.
    // When wired, this will dispatch to the Wails App.SaveSettings() binding.
  }

  return (
    <form
      class="spf-form"
      aria-label="Settings"
      // Prevent browser default form submission — Save uses type="button".
      onSubmit={(e) => e.preventDefault()}
    >

      {/* ── DGraph Connection ──────────────────────────────────────────── */}
      <fieldset class="spf-fieldset">
        <legend class="spf-legend">DGraph connection</legend>
        <p class="spf-description">
          Endpoint, credentials, and pool sizing. Saved values take effect on
          the next connection. Inputs are placeholders until the DGraph adapter
          drop lands.
        </p>

        <div class="spf-field">
          <label class="spf-label" htmlFor="spf-dgraph-endpoint">
            Endpoint
          </label>
          <input
            class="spf-input"
            id="spf-dgraph-endpoint"
            type="text"
            inputMode="url"
            autocomplete="off"
            spellcheck={false}
            placeholder="localhost:9080"
            value={dgraphEndpoint()}
            onInput={(e) => setDgraphEndpoint(e.currentTarget.value)}
            aria-describedby="spf-dgraph-endpoint-hint"
          />
          <span class="spf-hint" id="spf-dgraph-endpoint-hint">
            DGraph gRPC endpoint (host:port).
          </span>
        </div>

        <div class="spf-field">
          <label class="spf-label" htmlFor="spf-dgraph-pool">
            Connection pool size
          </label>
          <input
            class="spf-input spf-input--narrow"
            id="spf-dgraph-pool"
            type="number"
            min={1}
            max={64}
            step={1}
            value={dgraphPoolSize()}
            onInput={(e) =>
              setDgraphPoolSize(Number(e.currentTarget.value))
            }
            aria-describedby="spf-dgraph-pool-hint"
          />
          <span class="spf-hint" id="spf-dgraph-pool-hint">
            Concurrent connections to keep open (1–64).
          </span>
        </div>

        <div class="spf-field spf-field--toggle">
          <input
            class="spf-checkbox"
            id="spf-dgraph-tls"
            type="checkbox"
            checked={dgraphTls()}
            onChange={(e) => setDgraphTls(e.currentTarget.checked)}
          />
          <label class="spf-label spf-label--toggle" htmlFor="spf-dgraph-tls">
            Enable TLS
          </label>
        </div>
      </fieldset>

      {/* ── LLM Providers ──────────────────────────────────────────────── */}
      <fieldset class="spf-fieldset">
        <legend class="spf-legend">LLM providers</legend>
        <p class="spf-description">
          Provider selection and per-provider credentials via the fantasy
          abstraction. Inputs are placeholders until the providers drop lands.
        </p>

        <div class="spf-field">
          <label class="spf-label" htmlFor="spf-llm-provider">
            Provider
          </label>
          <select
            class="spf-select"
            id="spf-llm-provider"
            value={llmProvider()}
            onChange={(e) => setLlmProvider(e.currentTarget.value)}
          >
            <option value="openai">OpenAI</option>
            <option value="anthropic">Anthropic</option>
            <option value="gemini">Gemini</option>
            <option value="ollama">Ollama (local)</option>
          </select>
        </div>

        <div class="spf-field">
          <label class="spf-label" htmlFor="spf-llm-key">
            API key
          </label>
          <input
            class="spf-input"
            id="spf-llm-key"
            type="password"
            autocomplete="current-password"
            placeholder="sk-…"
            value={llmApiKey()}
            onInput={(e) => setLlmApiKey(e.currentTarget.value)}
            aria-describedby="spf-llm-key-hint"
          />
          <span class="spf-hint" id="spf-llm-key-hint">
            Stored in the OS keychain when wired; never in plain config.
          </span>
        </div>

        <div class="spf-field">
          <label class="spf-label" htmlFor="spf-llm-model">
            Default model
          </label>
          <input
            class="spf-input"
            id="spf-llm-model"
            type="text"
            autocomplete="off"
            spellcheck={false}
            placeholder="gpt-4o"
            value={llmModel()}
            onInput={(e) => setLlmModel(e.currentTarget.value)}
          />
        </div>
      </fieldset>

      {/* ── Ingestion mode ─────────────────────────────────────────────── */}
      <fieldset class="spf-fieldset">
        <legend class="spf-legend">Ingestion mode</legend>
        <p class="spf-description">
          Default enrichment level and per-artifact override behavior. Inputs
          are placeholders until the ingestion drop lands.
        </p>

        <div class="spf-field">
          <label class="spf-label" htmlFor="spf-enrichment">
            Default enrichment
          </label>
          <select
            class="spf-select"
            id="spf-enrichment"
            value={ingestionEnrichment()}
            onChange={(e) => setIngestionEnrichment(e.currentTarget.value)}
            aria-describedby="spf-enrichment-hint"
          >
            <option value="full_enrichment">Full enrichment</option>
            <option value="partial_enrichment">Partial enrichment</option>
            <option value="no_enrichment">No enrichment (index only)</option>
          </select>
          <span class="spf-hint" id="spf-enrichment-hint">
            Applied to every new artifact unless overridden per-artifact.
          </span>
        </div>

        <div class="spf-field spf-field--toggle">
          <input
            class="spf-checkbox"
            id="spf-ingestion-override"
            type="checkbox"
            checked={ingestionOverride()}
            onChange={(e) => setIngestionOverride(e.currentTarget.checked)}
          />
          <label
            class="spf-label spf-label--toggle"
            htmlFor="spf-ingestion-override"
          >
            Allow per-artifact override
          </label>
        </div>
      </fieldset>

      {/* ── Form actions ───────────────────────────────────────────────── */}
      <div class="spf-actions" role="group" aria-label="Form actions">
        <button
          class="spf-btn spf-btn--secondary"
          type="button"
          onClick={handleReset}
        >
          Reset to defaults
        </button>
        <button
          class="spf-btn spf-btn--primary"
          type="button"
          disabled={!hasChanges()}
          aria-disabled={!hasChanges()}
          onClick={handleSave}
          title={
            hasChanges()
              ? "Save is a no-op until domain adapters land."
              : "No changes to save."
          }
        >
          Save settings
        </button>
      </div>

      <style>{`
        /* ─── Container context ───────────────────────────────────────────
         * Named container so nested @container rules query THIS element,
         * not an ancestor. Parent (.setting-section or page padding) sets
         * the available inline size; the form adapts internally. */
        .spf-form {
          container: settings-form / inline-size;
          display: flex;
          flex-direction: column;
          gap: var(--space-6, 1.5rem);
          width: 100%;
          max-width: 720px;
        }

        /* ─── Fieldset chrome ─────────────────────────────────────────── */
        .spf-fieldset {
          border: 1px solid var(--border-subtle, rgba(0, 0, 0, 0.08));
          border-radius: var(--radius-3, 8px);
          padding: var(--space-5, 1.25rem);
          margin: 0;
          display: flex;
          flex-direction: column;
          gap: var(--space-4, 1rem);
        }

        .spf-legend {
          font-family: var(--font-serif, ui-serif, Georgia, serif);
          font-size: var(--text-xl, 1.375rem);
          font-weight: var(--weight-regular, 400);
          color: var(--text-primary);
          padding: 0 var(--space-2, 0.5rem);
          line-height: var(--leading-tight, 1.2);
        }

        .spf-description {
          color: var(--text-secondary);
          margin: 0;
          font-size: var(--text-sm, 0.875rem);
          line-height: var(--leading-relaxed, 1.7);
        }

        /* ─── Field rows (stacked by default; 2-col at ≥480px container) ─ */
        .spf-field {
          display: grid;
          grid-template-columns: 1fr;
          gap: var(--space-1, 0.25rem) var(--space-4, 1rem);
          align-items: start;
        }

        @container settings-form (min-width: 480px) {
          .spf-field {
            grid-template-columns: minmax(140px, 200px) 1fr;
            align-items: center;
          }

          /* Hint spans full row below the control column. */
          .spf-field .spf-hint {
            grid-column: 2;
          }
        }

        /* Toggle rows: inline checkbox + label side-by-side regardless of
         * viewport. No separate hint needed for toggles. */
        .spf-field--toggle {
          display: flex;
          flex-direction: row;
          align-items: center;
          gap: var(--space-3, 0.75rem);
        }

        /* ─── Labels ──────────────────────────────────────────────────── */
        .spf-label {
          font-size: var(--text-sm, 0.875rem);
          font-weight: var(--weight-medium, 500);
          color: var(--text-primary);
          line-height: var(--leading-snug, 1.35);
        }

        .spf-label--toggle {
          font-weight: var(--weight-regular, 400);
          color: var(--text-primary);
          cursor: pointer;
        }

        /* ─── Inputs + selects ────────────────────────────────────────── */
        .spf-input,
        .spf-select {
          width: 100%;
          padding: var(--space-2, 0.5rem) var(--space-3, 0.75rem);
          background: var(--bg-surface, #fcfcfc);
          border: 1px solid var(--border-subtle, rgba(0, 0, 0, 0.08));
          border-radius: var(--radius-2, 5px);
          color: var(--text-primary);
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          font-size: var(--text-sm, 0.875rem);
          line-height: var(--leading-normal, 1.55);
          transition: border-color var(--duration-fast, 120ms) var(--ease-out, ease);
          box-sizing: border-box;
        }

        .spf-input:focus-visible,
        .spf-select:focus-visible {
          outline: none;
          border-color: var(--accent, #dd9f57);
          box-shadow: var(--focus-ring, 0 0 0 1px rgba(221, 159, 87, 0.42));
        }

        /* Narrow number input — width fits 2-digit values. */
        .spf-input--narrow {
          width: 6rem;
          text-align: right;
        }

        /* ─── Checkbox (toggle semantics) ─────────────────────────────── */
        .spf-checkbox {
          width: 1rem;
          height: 1rem;
          accent-color: var(--accent, #dd9f57);
          cursor: pointer;
          flex-shrink: 0;
          margin: 0;
        }

        .spf-checkbox:focus-visible {
          outline: 2px solid var(--accent, #dd9f57);
          outline-offset: 2px;
        }

        /* ─── Hint text ───────────────────────────────────────────────── */
        .spf-hint {
          font-size: var(--text-xs, 0.75rem);
          color: var(--text-tertiary, #6e7280);
          line-height: var(--leading-normal, 1.55);
        }

        /* ─── Actions row ─────────────────────────────────────────────── */
        .spf-actions {
          display: flex;
          flex-direction: row;
          gap: var(--space-3, 0.75rem);
          flex-wrap: wrap;
          justify-content: flex-end;
        }

        @container settings-form (max-width: 420px) {
          .spf-actions {
            flex-direction: column-reverse;
          }
        }

        /* ─── Buttons ─────────────────────────────────────────────────── */
        .spf-btn {
          padding: var(--space-2, 0.5rem) var(--space-5, 1.25rem);
          border-radius: var(--radius-2, 5px);
          font-family: var(--font-sans, ui-sans-serif, system-ui, sans-serif);
          font-size: var(--text-sm, 0.875rem);
          font-weight: var(--weight-medium, 500);
          line-height: var(--leading-snug, 1.35);
          cursor: pointer;
          transition:
            background var(--duration-fast, 120ms) var(--ease-out, ease),
            color var(--duration-fast, 120ms) var(--ease-out, ease),
            border-color var(--duration-fast, 120ms) var(--ease-out, ease);
          border: 1px solid transparent;
        }

        .spf-btn:focus-visible {
          outline: none;
          box-shadow: var(--focus-ring, 0 0 0 1px rgba(221, 159, 87, 0.42));
        }

        .spf-btn--primary {
          background: var(--accent, #dd9f57);
          color: #1c1e28;
          border-color: var(--accent, #dd9f57);
        }

        .spf-btn--primary:hover:not(:disabled) {
          background: var(--accent-hover, #e3a868);
          border-color: var(--accent-hover, #e3a868);
        }

        .spf-btn--primary:disabled,
        .spf-btn--primary[aria-disabled="true"] {
          opacity: 0.4;
          cursor: not-allowed;
        }

        .spf-btn--secondary {
          background: transparent;
          color: var(--text-secondary, #545862);
          border-color: var(--border-subtle, rgba(0, 0, 0, 0.08));
        }

        .spf-btn--secondary:hover {
          background: var(--bg-hover, rgba(221, 159, 87, 0.07));
          color: var(--text-primary);
        }

        /* ─── Responsive @media fallback (≤ 640px) ────────────────────── */
        /* Container queries handle the label/control rhythm. This @media
         * rule handles viewport-level concerns: tighter fieldset padding at
         * truly narrow screens (375px), matching .setting-section in
         * settings.astro. */
        @media (max-width: 640px) {
          .spf-fieldset {
            padding: var(--space-4, 1rem);
          }

          .spf-legend {
            font-size: var(--text-lg, 1.125rem);
          }
        }
      `}</style>
    </form>
  );
}
