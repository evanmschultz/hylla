/**
 * IngestProgressBar — prop-driven ingestion progress indicator.
 *
 * Pure SolidJS SFC. No Wails imports, no service calls, no internal timers or
 * polling. All state is derived from props. The parent owns progress state and
 * passes it down.
 *
 * States
 * ------
 * - pending   : run queued, not yet started (indeterminate — no aria-valuenow)
 * - running   : actively ingesting (determinate — aria-valuenow = percent)
 * - complete  : run finished successfully (determinate — 100%)
 * - error     : run terminated with an error (determinate — frozen percent)
 *
 * Accessibility
 * -------------
 * Uses `role="progressbar"` (not native `<progress>`) to enable full CSS
 * state-driven fill colouring via `data-state` without vendor-prefixed
 * pseudo-elements. All required ARIA attributes are present:
 *   - aria-label     : human-readable name (via `label` prop)
 *   - aria-valuenow  : current percent (omitted when state is "pending" to
 *                      signal an indeterminate bar — per ARIA 1.2 §6.6)
 *   - aria-valuemin  : always 0
 *   - aria-valuemax  : always 100
 *
 * Status colour is NEVER the sole indicator. Each state pairs a colour with a
 * visible icon (Unicode symbol, aria-hidden) and status text. High-contrast
 * contexts receive the same text/icon — no colour-only information.
 *
 * Responsive
 * ----------
 * At 375px: label + count stack vertically, bar fills full width.
 * At 768px: label + count on one row, aligned left/right.
 * At 1280px: compact, max-width capped — does not over-expand.
 *
 * CSS layers
 * ----------
 * Uses `@layer components` so host pages can override without specificity
 * battles. All values use design tokens from `@hylla/stil` via CSS custom
 * properties (loaded by StilLayout or the host page).
 */

import { type Component, createMemo } from "solid-js";
import "./IngestProgressBar.css";

// ── Types ──────────────────────────────────────────────────────────────────

export type IngestStatus = "pending" | "running" | "complete" | "error";

export interface IngestProgressBarProps {
  /** Accessible name for the progress bar — rendered as a visible label. */
  label: string;
  /** Current lifecycle state of the ingestion run. */
  status: IngestStatus;
  /**
   * Ingestion completion percentage (0–100).
   * Values outside this range are clamped.
   * Ignored for `pending` state (indeterminate).
   */
  percent?: number;
  /** Number of items processed so far. Optional; renders in the count row. */
  processed?: number;
  /** Total number of items to process. Optional; renders in the count row. */
  total?: number;
  /** Short status message, e.g. "Resolving symbols…". Falls back to a default. */
  statusText?: string;
}

// ── State metadata ─────────────────────────────────────────────────────────

interface StateConfig {
  /** aria-hidden icon paired with status text — colour is not the sole cue. */
  icon: string;
  /** Default status text when the caller does not provide one. */
  defaultText: string;
}

const STATE_CONFIG: Record<IngestStatus, StateConfig> = {
  pending: { icon: "—", defaultText: "Queued" },
  running: { icon: "…", defaultText: "Ingesting" },
  complete: { icon: "✓", defaultText: "Complete" },
  error: { icon: "✗", defaultText: "Error" },
};

// ── Component ──────────────────────────────────────────────────────────────

const IngestProgressBar: Component<IngestProgressBarProps> = (props) => {
  // Clamp percent to [0, 100] and floor to integer.
  const clampedPercent = createMemo(() => {
    if (props.status === "pending") return 0;
    const raw = props.percent ?? 0;
    return Math.min(100, Math.max(0, Math.floor(raw)));
  });

  // For "complete" state always show 100% fill regardless of prop.
  const fillPercent = createMemo(() =>
    props.status === "complete" ? 100 : clampedPercent()
  );

  const config = createMemo(() => STATE_CONFIG[props.status]);

  const resolvedText = createMemo(
    () => props.statusText ?? config().defaultText
  );

  // aria-valuenow is omitted for pending (indeterminate) per ARIA 1.2 §6.6.
  const ariaNow = createMemo(
    () =>
      props.status === "pending"
        ? undefined
        : clampedPercent()
  );

  const hasCount = createMemo(
    () =>
      props.processed !== undefined && props.total !== undefined
  );

  return (
    <div
      class="ipb-root"
      data-state={props.status}
    >
      {/* ── Header row: label + count ──────────────────────────────────── */}
      <div class="ipb-header">
        <span class="ipb-label">{props.label}</span>
        {hasCount() && (
          <span class="ipb-count" aria-label={`${props.processed} of ${props.total} items`}>
            {props.processed}/{props.total}
          </span>
        )}
      </div>

      {/* ── Progress track ────────────────────────────────────────────── */}
      <div
        class="ipb-track"
        role="progressbar"
        aria-label={props.label}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={ariaNow()}
        aria-valuetext={`${fillPercent()}% — ${resolvedText()}`}
      >
        <div
          class="ipb-fill"
          style={{ width: `${fillPercent()}%` }}
        />
      </div>

      {/* ── Status row: icon + text (never colour-only) ───────────────── */}
      <div class="ipb-status">
        <span class="ipb-status-icon" aria-hidden="true">{config().icon}</span>
        <span class="ipb-status-text">{resolvedText()}</span>
        {props.status !== "pending" && (
          <span class="ipb-percent">{fillPercent()}%</span>
        )}
      </div>
    </div>
  );
};

export default IngestProgressBar;

