/**
 * SearchResultRow — pure Solid SFC for a single hybrid search result.
 *
 * Prop-driven, mock-data compatible. Zero Wails / Go binding / service imports.
 * Layout: CSS Grid — title + metadata on the left, score badge + source tag
 * on the right. Action target (open) is a semantic <button> so it is fully
 * keyboard-reachable (Tab + Enter / Space).
 *
 * Responsive breakpoints (CSS-only, no JS):
 *   375px  — stacked metadata; score + source wrap below title column.
 *   768px  — compact two-column rhythm.
 *   1280px — denser row with wider metadata column, no overlap.
 *
 * Accessibility:
 *   - <div role="listitem"> so axe's listitem rule is satisfied even when
 *     Astro's <astro-island> wrapper is injected between the <ul> parent
 *     and this element. <li> requires a direct <ul>/<ol> parent per the
 *     ARIA spec; <div role="listitem"> carries the same semantic without
 *     the DOM-ancestry constraint.
 *   - aria-label on the action button names the target result unambiguously.
 *   - score rendered as a <span> with an sr-only label so screen readers
 *     announce "Score: 0.87" rather than a bare number.
 *   - No duplicate noisy labels.
 *   - :focus-visible ring uses var(--focus-ring) from stil tokens.
 */

import { type Component } from "solid-js";

export interface SearchResultRowProps {
  /** Unique result identifier (e.g. DGraph UID or node path). */
  id: string;
  /** Primary display title of the result — typically a symbol or file path. */
  title: string;
  /** Source artifact identifier (e.g. "github.com/org/repo@branch"). */
  source: string;
  /** Short kind label for the result (e.g. "function", "type", "file"). */
  kind: string;
  /** Relevance score in [0, 1] range. */
  score: number;
  /**
   * Optional short summary / docstring snippet shown as secondary text.
   * Truncated to one line via CSS.
   */
  summary?: string;
  /**
   * Called when the user activates the row (click or keyboard).
   * Receives the result id so the caller can navigate or expand.
   */
  onOpen?: (id: string) => void;
  /** When true, renders the row in a selected / highlighted state. */
  selected?: boolean;
}

const SearchResultRow: Component<SearchResultRowProps> = (props) => {
  const scorePercent = () => Math.round(props.score * 100);

  const handleOpen = () => {
    props.onOpen?.(props.id);
  };

  return (
    <div
      role="listitem"
      class={`search-result-row${props.selected ? " is-selected" : ""}`}
      data-result-id={props.id}
    >
      {/* Row grid: [kind-badge | title+meta | score+source | action] */}
      <span
        class="search-result-kind"
        aria-label={`Kind: ${props.kind}`}
      >
        {props.kind}
      </span>

      <div class="search-result-body">
        <span class="search-result-title">{props.title}</span>
        {props.summary && (
          <span class="search-result-summary">{props.summary}</span>
        )}
      </div>

      <div class="search-result-meta">
        <span class="search-result-score">
          <span class="sr-only">Score: </span>
          {scorePercent()}%
        </span>
        <span class="search-result-source">{props.source}</span>
      </div>

      <button
        type="button"
        class="search-result-action"
        aria-label={`Open result: ${props.title}`}
        onClick={handleOpen}
      >
        <span aria-hidden="true">→</span>
      </button>

      <style>{`
        .search-result-row {
          display: grid;
          grid-template-columns: 72px 1fr auto 40px;
          align-items: center;
          gap: var(--space-3, 0.75rem);
          padding: var(--space-3, 0.75rem) var(--space-4, 1rem);
          border-radius: var(--radius-2, 5px);
          list-style: none;
          background: transparent;
          transition:
            background-color var(--duration-fast, 120ms) var(--ease-out, ease),
            color var(--duration-fast, 120ms) var(--ease-out, ease);
        }

        .search-result-row:hover {
          background: var(--bg-hover, rgba(221, 159, 87, 0.07));
        }

        .search-result-row.is-selected {
          background: var(--bg-selected, rgba(221, 159, 87, 0.14));
        }

        /* ─── Kind badge ─────────────────────────────────────────────── */
        .search-result-kind {
          display: inline-flex;
          align-items: center;
          justify-content: center;
          padding: 2px var(--space-2, 0.5rem);
          background: var(--accent-soft, rgba(221, 159, 87, 0.14));
          color: var(--text-primary, #1c1e28);
          font-family: var(--font-mono, monospace);
          font-size: var(--text-xs, 0.75rem);
          font-weight: var(--weight-medium, 500);
          border-radius: var(--radius-1, 2px);
          letter-spacing: var(--tracking-wide, 0.02em);
          white-space: nowrap;
          overflow: hidden;
          text-overflow: ellipsis;
        }

        /* ─── Body: title + summary ──────────────────────────────────── */
        .search-result-body {
          display: flex;
          flex-direction: column;
          gap: var(--space-1, 0.25rem);
          min-width: 0;
        }

        .search-result-title {
          font-family: var(--font-mono, monospace);
          font-size: var(--text-sm, 0.875rem);
          font-weight: var(--weight-medium, 500);
          color: var(--text-primary, #1c1e28);
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
          line-height: var(--leading-snug, 1.35);
        }

        .search-result-summary {
          font-size: var(--text-xs, 0.75rem);
          color: var(--text-secondary, #545862);
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
          line-height: var(--leading-normal, 1.55);
        }

        /* ─── Meta: score + source ───────────────────────────────────── */
        .search-result-meta {
          display: flex;
          flex-direction: column;
          align-items: flex-end;
          gap: var(--space-1, 0.25rem);
          min-width: 0;
        }

        .search-result-score {
          font-family: var(--font-mono, monospace);
          font-size: var(--text-xs, 0.75rem);
          font-weight: var(--weight-semibold, 600);
          color: var(--text-primary, #1c1e28);
          font-variant-numeric: tabular-nums;
          white-space: nowrap;
        }

        .search-result-source {
          font-size: var(--text-xs, 0.75rem);
          color: var(--text-secondary, #545862);
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
          max-width: 180px;
          text-align: right;
        }

        /* ─── Action button ──────────────────────────────────────────── */
        .search-result-action {
          display: inline-flex;
          align-items: center;
          justify-content: center;
          width: 32px;
          height: 32px;
          border: none;
          border-radius: var(--radius-2, 5px);
          background: transparent;
          color: var(--text-tertiary, #6e7280);
          font-size: var(--text-base, 1rem);
          cursor: pointer;
          padding: 0;
          transition:
            background-color var(--duration-fast, 120ms) var(--ease-out, ease),
            color var(--duration-fast, 120ms) var(--ease-out, ease);
        }

        .search-result-action:hover {
          background: var(--bg-hover, rgba(221, 159, 87, 0.07));
          color: var(--text-primary, #1c1e28);
        }

        .search-result-action:focus-visible {
          outline: none;
          box-shadow: var(--focus-ring, 0 0 0 1px rgba(221, 159, 87, 0.42));
        }

        /* ─── Screen-reader only utility ─────────────────────────────── */
        .sr-only {
          position: absolute;
          width: 1px;
          height: 1px;
          padding: 0;
          margin: -1px;
          overflow: hidden;
          clip: rect(0, 0, 0, 0);
          white-space: nowrap;
          border-width: 0;
        }

        /* ─── Tablet: 641px–880px ────────────────────────────────────
         * Narrow the source max-width; kind badge stays visible. */
        @media (max-width: 880px) {
          .search-result-row {
            grid-template-columns: 60px 1fr auto 36px;
            gap: var(--space-2, 0.5rem);
          }

          .search-result-source {
            max-width: 120px;
          }
        }

        /* ─── Mobile: ≤640px ─────────────────────────────────────────
         * Two-row layout: kind + title on first row, score + source
         * stacked below. Action button stays in its own column on the
         * right. No JS — CSS grid area reassignment only. */
        @media (max-width: 640px) {
          .search-result-row {
            grid-template-columns: 1fr auto;
            grid-template-rows: auto auto;
            grid-template-areas:
              "body  action"
              "meta  action";
            gap: var(--space-2, 0.5rem) var(--space-3, 0.75rem);
            padding: var(--space-3, 0.75rem) var(--space-3, 0.75rem);
          }

          .search-result-kind {
            display: none;
          }

          .search-result-body {
            grid-area: body;
          }

          .search-result-meta {
            grid-area: meta;
            flex-direction: row;
            align-items: center;
            justify-content: flex-start;
            gap: var(--space-2, 0.5rem);
          }

          .search-result-source {
            max-width: 160px;
            text-align: left;
          }

          .search-result-action {
            grid-area: action;
            align-self: center;
          }
        }
      `}</style>
    </div>
  );
};

export default SearchResultRow;
