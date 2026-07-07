/**
 * ArtifactRow — pure Solid SFC for a single ingested-artifact list item.
 *
 * All data is mock/prop-driven. No Wails bindings, no Go service imports,
 * no generated wails.d.ts types consumed here. The component is an island
 * only in so far as SolidJS props carry optional callbacks; there is no
 * internal client state beyond a prop-controlled `selected` flag.
 *
 * Layout: CSS Grid for metadata columns (see ArtifactRow.css), `@container`
 * on the root `<li>`, no JS layout measurement. Focus is keyboard-reachable
 * via the inner `<button>` which carries the accessible name for the row.
 *
 * Styles: ./ArtifactRow.css — imported as a static asset by Astro/Vite at
 * build time. Tokens reference @hylla/stil/src/styles/tokens.css (loaded
 * globally in StilLayout.astro). No inline styles, no CSS-in-JS.
 *
 * Tokens used (from @hylla/stil/src/styles/tokens.css):
 *   --bg-hover, --bg-selected, --bg-surface
 *   --text-primary, --text-secondary, --text-tertiary
 *   --accent, --accent-soft, --accent-pressed, --accent-hover (dark)
 *   --focus-ring
 *   --font-sans, --font-mono
 *   --text-xs, --text-sm
 *   --weight-medium, --weight-semibold
 *   --leading-snug
 *   --tracking-wide, --tracking-tight
 *   --space-2, --space-3, --space-4
 *   --radius-1, --radius-2
 *   --duration-fast, --ease-out
 */

import type { Component } from "solid-js";
import "./ArtifactRow.css";

/** Artifact kind — mirrors the Go `artifact.Kind` enum surface without importing it. */
export type ArtifactKind =
  | "go"
  | "typescript"
  | "python"
  | "rust"
  | "markdown"
  | "unknown";

/** Ingestion status for display-only affordance. */
export type ArtifactStatus = "ready" | "ingesting" | "error" | "stale";

/** All data for one artifact row, fully prop-driven. */
export interface ArtifactRowProps {
  /** Short human-readable title (e.g. `github.com/org/repo`). */
  title: string;
  /** Canonical artifact ref (e.g. `github.com/org/repo@main`). */
  ref: string;
  /** Source language / file type. */
  kind: ArtifactKind;
  /** Current ingestion status. */
  status: ArtifactStatus;
  /** ISO-8601 last-ingested timestamp string, e.g. `"2026-05-23T06:00:00Z"`. */
  lastIngested?: string;
  /** When true the row renders in the selected visual state. */
  selected?: boolean;
  /** Called when the row's primary action button is activated (click or Enter/Space). */
  onOpen?: (ref: string) => void;
}

/** Human labels for ArtifactKind. */
const KIND_LABEL: Record<ArtifactKind, string> = {
  go: "Go",
  typescript: "TypeScript",
  python: "Python",
  rust: "Rust",
  markdown: "Markdown",
  unknown: "Unknown",
};

/** Human labels for ArtifactStatus. */
const STATUS_LABEL: Record<ArtifactStatus, string> = {
  ready: "Ready",
  ingesting: "Ingesting",
  error: "Error",
  stale: "Stale",
};

/**
 * ArtifactRow renders a single artifact as a keyboard-focusable listitem with
 * CSS Grid metadata columns. The root element is `<div role="listitem">` rather
 * than `<li>` so that Astro's `<astro-island>` wrapper (inserted between the
 * fixture `<ul>` and the component root) does not break axe's `listitem` rule,
 * which checks direct DOM parent for `<li>` elements. `role="listitem"` on a
 * `<div>` preserves ARIA list semantics (NVDA/VoiceOver announce it as a list
 * item via the ARIA role) without triggering the structural rule.
 */
const ArtifactRow: Component<ArtifactRowProps> = (props) => {
  const handleClick = () => {
    props.onOpen?.(props.ref);
  };

  return (
    <div role="listitem" class="artifact-row-item">
      {/*
       * The <button> is the single interactive element that carries the
       * accessible name for the row. `aria-pressed` communicates the
       * selected/open state. Accessible name (aria-label) includes title,
       * kind, and status — the visible text alone is not enough since the
       * ref and date are aria-hidden.
       *
       * Keyboard: native button role handles Enter + Space without additional
       * onKeyDown handlers. No custom role="row" or role="gridcell" is used
       * to keep the a11y tree simple and compliant without a full ARIA grid.
       */}
      <button
        type="button"
        class="artifact-row"
        classList={{ "is-selected": !!props.selected }}
        aria-label={`Open ${props.title} — ${KIND_LABEL[props.kind]}, status: ${STATUS_LABEL[props.status]}`}
        aria-pressed={props.selected ? "true" : "false"}
        onClick={handleClick}
      >
        {/* Column 1: kind badge */}
        <span class="artifact-row-kind" aria-hidden="true">
          {KIND_LABEL[props.kind]}
        </span>

        {/* Column 2: title + ref */}
        <span class="artifact-row-identity">
          <span class="artifact-row-title">{props.title}</span>
          <span class="artifact-row-ref" aria-hidden="true">
            {props.ref}
          </span>
        </span>

        {/* Column 3: status */}
        <span
          class="artifact-row-status"
          data-status={props.status}
          aria-hidden="true"
        >
          {STATUS_LABEL[props.status]}
        </span>

        {/* Column 4: last-ingested timestamp (hidden at narrow viewports via CSS) */}
        <span class="artifact-row-date" aria-hidden="true">
          {props.lastIngested ?? "—"}
        </span>
      </button>
    </div>
  );
};

export default ArtifactRow;
