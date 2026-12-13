/**
 * Search-first query engine for the graph window: a debounced,
 * cancel-on-retype driver over {@link HyllaClient.search} plus its cursor-paged
 * load-more. WHY a framework-free {@link SearchRunner} core wrapped by the
 * {@link useSearch} hook: the debounce + in-flight-cancel + page-append logic is
 * the load-bearing part and must be unit-testable in vitest's node env (no DOM,
 * no testing-library — mirrors `useFold`'s extracted `collectDescendants`), so it
 * lives in a plain class the hook merely bridges to React state.
 *
 * NO SILENT CAPS: a truncated {@link Page} surfaces its
 * `next_cursor` as a walkable load-more, never a silently dropped tail — the
 * runner threads `after` through {@link SearchQuery} exactly as the adapter
 * returned it.
 */

import {
  type Cursor,
  createHyllaClient,
  type HyllaClient,
  HyllaClientError,
  type Scope,
  type SearchHit,
  type SearchLimited,
} from "@/lib/hylla";
import { useCallback, useEffect, useRef, useState } from "react";

/** Debounce window (ms) between the last keystroke/facet change and the fetch —
 * long enough to coalesce a burst of typing into ONE request, short enough to
 * feel live. Single named const so it is tuned in one place + injectable in tests. */
export const SEARCH_DEBOUNCE_MS = 250;

/**
 * The user-controlled search inputs a {@link SearchRunner} turns into a
 * {@link SearchQuery}. `kind`/`language` are `null` for "any" (facet cleared);
 * `scope` pins the search to the viewed artifact (or `null` = whole corpus) so
 * hits align with what the canvas can focus. The free-text `query`, facets, and
 * scope together form the identity a load-more reuses (only `after` advances).
 */
export interface SearchParams {
  /** Free-text query string; an empty/whitespace value resets to idle (no fetch). */
  query: string;
  /** Strict structural-kind filter, or `null` for any kind. */
  kind: string | null;
  /** Language facet, or `null` for any language. */
  language: string | null;
  /** Scope filter — the viewed artifact, or `null` for the whole corpus. */
  scope: Scope | null;
}

/** Lifecycle of a search: `idle` (no query) · `loading` (first page in flight) ·
 * `loaded` (a page landed, possibly empty) · `error` (surfaced fail-loud). */
export type SearchStatus = "idle" | "loading" | "loaded" | "error";

/**
 * Observable search state the {@link useSearch} hook mirrors into React. `hits`
 * accumulates across load-more; `nextCursor !== null` is the ONLY load-more gate
 * (a drained page nulls it); `truncated` echoes the adapter's explicit cut flag
 * so the UI can state it out loud. `query` is the query that produced the current
 * `hits` — used for an honest empty-state message, never the live input box.
 */
export interface SearchState {
  status: SearchStatus;
  /** True while a load-more append is in flight (distinct from a fresh `loading`). */
  loadingMore: boolean;
  hits: SearchHit[];
  /** Adapter continuation for the next page, or `null` when the page is drained. */
  nextCursor: Cursor | null;
  /** The adapter's explicit "this page was cut" flag, never a silent cap. */
  truncated: boolean;
  /** Plain-language failure the pane shows when `status === "error"`, else `null`. */
  error: SearchFailure | null;
  /** The query string behind the current `hits` (empty-state messaging). */
  query: string;
  /** The answer's `limited` mark: its meaning search could not run, so the
   * hits are keyword hits. `null` when the answer carries none. */
  limited: SearchLimited | null;
}

/** The resting state before any query — no hits, nothing in flight, no error. */
export const IDLE_SEARCH_STATE: SearchState = {
  status: "idle",
  loadingMore: false,
  hits: [],
  nextCursor: null,
  truncated: false,
  error: null,
  query: "",
  limited: null,
};

/**
 * A search failure as a READER can act on it (RULE ZERO): a short title, one
 * line of what happened, one line of what to do, and the raw transport text
 * kept apart as `detail` for progressive disclosure. WHY split rather than one
 * string: `HyllaClientError.message` is wire jargon ("invoke hylla_search
 * failed"), which names no action and reads as a crash to the person typing.
 */
export interface SearchFailure {
  title: string;
  what: string;
  next: string;
  /** Raw underlying message — shown only behind a disclosure, never first. */
  detail: string;
}

/**
 * Maps a throw off {@link HyllaClient.search} onto {@link SearchFailure}.
 * Branches on the typed `kind`, never on message text (mirrors the Rust
 * typed-variant policy), so new transport wording cannot silently change what
 * the user is told.
 */
export function explainSearchFailure(err: unknown): SearchFailure {
  const detail = err instanceof Error ? err.message : String(err);
  if (err instanceof HyllaClientError) {
    switch (err.kind) {
      case "network":
        return {
          title: "Can't reach Hylla",
          what: "The Hylla backend did not answer.",
          next: "Check it is running, then search again.",
          detail,
        };
      case "http":
        return {
          title: "Search was refused",
          what: `The backend rejected the search (status ${err.status ?? "unknown"}).`,
          next: "Try a different query, or check the backend log.",
          detail,
        };
      case "tauri":
        // The desktop answering with its own words, or its error object, is a
        // refusal: it was reached, so restarting is not the fix.
        if (err.body !== undefined || typeof err.cause === "string")
          return {
            title: "Search was refused",
            what: "Hylla's backend refused the search.",
            next: "Technical detail below says why.",
            detail,
          };
        return {
          title: "Search did not run",
          what: "The app could not reach its own backend.",
          next: "Restart Hylla, then search again.",
          detail,
        };
      case "decode":
        return {
          title: "Unreadable answer",
          what: "The backend sent something Hylla could not read.",
          next: "This is a bug. Check the backend log.",
          detail,
        };
    }
  }
  return {
    title: "Search failed",
    what: "Something went wrong running the search.",
    next: "Try again.",
    detail,
  };
}

/**
 * Framework-free search driver: debounces {@link submit}, cancels the prior
 * request on retype, and appends cursor pages on {@link loadMore}. Emits every
 * state transition through the `onState` sink the hook wires to `setState`.
 *
 * CANCEL-ON-RETYPE: each in-flight fetch carries its own {@link AbortController};
 * a new submit/load-more/dispose aborts the previous one, and every resolution
 * checks `signal.aborted` BEFORE writing — so a stale response (the client
 * surface takes no signal, so its bytes may still land) can never clobber the
 * live query's results. The debounce timer is cleared on retype too, so a burst
 * of keystrokes fires at most one fetch.
 */
export class SearchRunner {
  private readonly client: HyllaClient;
  private readonly onState: (next: SearchState) => void;
  private readonly debounceMs: number;

  private state: SearchState = IDLE_SEARCH_STATE;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private currentAc: AbortController | null = null;
  /** Params behind the current result set — reused (with an advancing `after`)
   * by {@link loadMore}. `null` until a search has actually dispatched. */
  private lastParams: SearchParams | null = null;

  /**
   * @param client the FE seam to query (a test may inject a stub).
   * @param onState sink invoked with the full next state on every transition.
   * @param debounceMs debounce window; defaults to {@link SEARCH_DEBOUNCE_MS}.
   */
  constructor(
    client: HyllaClient,
    onState: (next: SearchState) => void,
    debounceMs: number = SEARCH_DEBOUNCE_MS,
  ) {
    this.client = client;
    this.onState = onState;
    this.debounceMs = debounceMs;
  }

  /** Merge a partial into the current state + emit; keeps `onState` the sole
   * publish point so no transition escapes the React mirror. */
  private setState(patch: Partial<SearchState>): void {
    this.state = { ...this.state, ...patch };
    this.onState(this.state);
  }

  /**
   * Debounced fresh search. An empty/whitespace query is NOT a request — it
   * cancels any pending/in-flight work and returns to {@link IDLE_SEARCH_STATE}
   * (blank box ⇒ no phantom "no results" panel). Otherwise schedules a first-page
   * fetch after {@link debounceMs}, cancelling the prior schedule/flight.
   */
  submit(params: SearchParams): void {
    if (this.timer) clearTimeout(this.timer);
    if (params.query.trim() === "") {
      this.currentAc?.abort();
      this.lastParams = null;
      this.state = IDLE_SEARCH_STATE;
      this.onState(this.state);
      return;
    }
    this.timer = setTimeout(() => {
      this.timer = null;
      void this.execute(params, null, false);
    }, this.debounceMs);
  }

  /**
   * Fetch + append the next page. No-op unless a search has run and left a
   * `nextCursor`, and never overlaps itself (`loadingMore` guard) — so the
   * "load more" affordance can be clicked freely without fanning out requests.
   */
  loadMore(): void {
    if (
      this.lastParams === null ||
      this.state.nextCursor === null ||
      this.state.loadingMore
    ) {
      return;
    }
    void this.execute(this.lastParams, this.state.nextCursor, true);
  }

  /**
   * Runs one page fetch. `append` distinguishes a load-more (concatenate onto the
   * existing hits, set `loadingMore`) from a fresh search (replace, set
   * `loading`). Aborts the prior flight first, then discards its OWN result if a
   * newer call aborted it mid-flight.
   *
   * MIXED-QUERY GUARD: a fresh search WIPES the prior page's hits/cursor/truncated
   * up front — otherwise the in-flight window would leave a stale load-more
   * clickable against the OLD query's cursor (paging one query into another). The
   * error path wipes them too so a failed search can never leave a stale count +
   * live load-more (which would then page the FAILED params against the prior
   * cursor). Honest-count invariant: counts/load-more only ever
   * describe the page currently on screen.
   */
  private async execute(
    params: SearchParams,
    after: Cursor | null,
    append: boolean,
  ): Promise<void> {
    this.currentAc?.abort();
    const ac = new AbortController();
    this.currentAc = ac;
    this.lastParams = params;
    this.setState(
      append
        ? { loadingMore: true, error: null }
        : {
            status: "loading",
            error: null,
            hits: [],
            nextCursor: null,
            truncated: false,
            query: "",
            limited: null,
          },
    );
    try {
      const page = await this.client.search({
        query: params.query,
        fields: [],
        imports: null,
        language: params.language,
        kind: params.kind,
        scope: params.scope,
        after,
      });
      if (ac.signal.aborted) return; // superseded by a newer query — discard.
      this.setState({
        status: "loaded",
        loadingMore: false,
        hits: append ? [...this.state.hits, ...page.items] : page.items,
        nextCursor: page.next_cursor,
        truncated: page.truncated,
        error: null,
        query: params.query,
        limited: page.limited ?? null,
      });
    } catch (err) {
      if (ac.signal.aborted) return; // aborted flights never surface an error.
      // Wipe result fields (incl. a load-more's prior hits): error is terminal
      // until retype, and nulling nextCursor makes loadMore() a no-op — so a
      // failed query can never be paged against a stale cursor.
      this.setState({
        status: "error",
        loadingMore: false,
        error: explainSearchFailure(err),
        hits: [],
        nextCursor: null,
        truncated: false,
        query: "",
        limited: null,
      });
    }
  }

  /**
   * Cancel any pending debounce + in-flight fetch. Idempotent and NON-terminal:
   * the runner stays reusable afterward, because React 19 StrictMode runs the
   * hook's cleanup between its double-mount and the surviving
   * mount reuses the same instance — a permanent teardown would dead-end it.
   */
  dispose(): void {
    if (this.timer) clearTimeout(this.timer);
    this.timer = null;
    this.currentAc?.abort();
  }
}

/** What {@link useSearch} returns: the live {@link SearchState} spread flat plus
 * the two stable action identities the pane binds to inputs/buttons. */
export interface UseSearch extends SearchState {
  /** Debounced fresh search (cancels prior). */
  submit: (params: SearchParams) => void;
  /** Append the next cursor page (no-op when drained). */
  loadMore: () => void;
}

/**
 * React bridge over {@link SearchRunner}. Owns ONE runner for the component's
 * lifetime (lazy ref init — never re-created on render, so a debounce/flight is
 * never orphaned), mirrors its emissions into state, and disposes pending work
 * on unmount. `submit`/`loadMore` are stable (the runner identity never changes)
 * so a caller can list them in effect deps without re-subscribing.
 *
 * @param client optional injected seam (tests / a shared client); defaults to the
 *   auto-detected transport.
 */
export function useSearch(client?: HyllaClient): UseSearch {
  const [state, setState] = useState<SearchState>(IDLE_SEARCH_STATE);
  const runnerRef = useRef<SearchRunner | null>(null);
  if (runnerRef.current === null) {
    runnerRef.current = new SearchRunner(
      client ?? createHyllaClient(),
      setState,
    );
  }
  const runner = runnerRef.current;

  useEffect(() => () => runner.dispose(), [runner]);

  const submit = useCallback(
    (params: SearchParams) => runner.submit(params),
    [runner],
  );
  const loadMore = useCallback(() => runner.loadMore(), [runner]);

  return { ...state, submit, loadMore };
}
