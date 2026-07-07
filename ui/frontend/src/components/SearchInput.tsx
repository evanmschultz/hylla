/**
 * SearchInput — pure SolidJS search input island.
 *
 * Renders a semantic `<form role="search">` containing a native
 * `<input type="search">` with a labelled clear button and submit button.
 * All interactive behavior (text entry, clear, submit) is intrinsic to
 * the input; no Wails / Go binding / service import is used.
 *
 * CSS-first focus ring:
 *   1. `.search-input-wrapper:has(input:focus-visible)` — container outline
 *      (Chromium 105+, Firefox 121+, Safari 15.4+).
 *   2. `input:focus-visible` direct fallback for engines without `:has()`.
 *
 * Clear button is visible only when the input has a value. The native
 * browser × decoration on `<input type="search">` is suppressed via
 * `::-webkit-search-cancel-button` to avoid a duplicate affordance.
 */

import { createSignal, createUniqueId, type Component, type JSX } from "solid-js";
import styles from "./SearchInput.module.css";

// ─── Props ─────────────────────────────────────────────────────────────────

export interface SearchInputProps {
  /** Placeholder text for the input. */
  placeholder?: string;
  /** Accessible label for the form landmark (`aria-label`). */
  label?: string;
  /** Called with the trimmed query string when the form is submitted. */
  onSubmit?: (query: string) => void;
  /** Initial value (uncontrolled seed). */
  initialValue?: string;
}

// ─── Component ─────────────────────────────────────────────────────────────

const SearchInput: Component<SearchInputProps> = (props) => {
  const fieldId = createUniqueId();
  const [value, setValue] = createSignal<string>(props.initialValue ?? "");

  const handleInput: JSX.EventHandlerUnion<HTMLInputElement, InputEvent> = (
    e,
  ) => {
    setValue(e.currentTarget.value);
  };

  const handleClear = (): void => {
    setValue("");
  };

  const handleSubmit: JSX.EventHandlerUnion<HTMLFormElement, SubmitEvent> = (
    e,
  ) => {
    e.preventDefault();
    const trimmed = value().trim();
    if (trimmed.length === 0) return;
    props.onSubmit?.(trimmed);
  };

  return (
    <form
      class={styles.form}
      role="search"
      aria-label={props.label ?? "Search artifacts"}
      on:submit={handleSubmit}
      data-testid="search-input-form"
    >
      <div class={styles.wrapper}>
        {/* Accessible label — visually hidden but read by screen readers */}
        <label class={styles.label} for={fieldId}>
          {props.label ?? "Search artifacts"}
        </label>

        <input
          id={fieldId}
          class={styles.field}
          type="search"
          name="q"
          value={value()}
          on:input={handleInput}
          placeholder={props.placeholder ?? "Search…"}
          autocomplete="off"
          spellcheck={false}
          data-testid="search-input-field"
        />

        {value().length > 0 && (
          <button
            type="button"
            class={styles.clearBtn}
            aria-label="Clear search"
            onClick={handleClear}
            data-testid="search-input-clear"
          >
            {/* × character — minimal, screenreader-hidden via aria-label */}
            <span aria-hidden="true">×</span>
          </button>
        )}

        <button
          type="submit"
          class={styles.submitBtn}
          aria-label="Submit search"
          disabled={value().trim().length === 0}
          data-testid="search-input-submit"
        >
          {/* Search icon glyph — decorative, action name conveyed by aria-label */}
          <span aria-hidden="true">⌕</span>
        </button>
      </div>
    </form>
  );
};

export default SearchInput;

