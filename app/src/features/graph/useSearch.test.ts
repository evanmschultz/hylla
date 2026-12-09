// @vitest-environment jsdom

import { desktop } from "@/features/kanban/desktop.test-support";
import {
  type HyllaClient,
  HyllaClientError,
  type Page,
  type Scope,
  type SearchHit,
  type SearchLimited,
  type SearchQuery,
} from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  explainSearchFailure,
  IDLE_SEARCH_STATE,
  SearchRunner,
  type SearchState,
} from "./useSearch";

/**
 * Locks the framework-free {@link SearchRunner} core — the debounce,
 * cancel-on-retype, and cursor-paged append the SEARCH-FIRST pane rests on —
 * through Hylla's own client on a desktop whose `hylla_search` answers when
 * the test says, so fake timers and held answers drive every ordering.
 */

afterEach(() => clearMocks());

const SCOPE: Scope = {
  Artifact: { artifact_id: "github.com/me/foo", branch: "main" },
};

function hit(id: string, kind = "code.function_item"): SearchHit {
  return { id, kind, name: id, language: "rust", score: 1 };
}

function page(
  items: SearchHit[],
  next: string | null,
  truncated: boolean,
): Page<SearchHit> {
  return { items, next_cursor: next, truncated };
}

/** Drains the microtask queue, so a desktop answer has crossed the client and
 * the runner's post-await setState has settled. Fake timers do NOT fake
 * microtasks, so real `await`s flush here. */
async function flush(): Promise<void> {
  for (let i = 0; i < 50; i += 1) await Promise.resolve();
}

function params(query: string) {
  return { query, kind: null, language: null, scope: SCOPE };
}

/** A desktop whose every `hylla_search` waits until the test answers it,
 * oldest first, and which records the exact {@link SearchQuery} sent. */
function searchDesktop(): {
  client: HyllaClient;
  calls: () => SearchQuery[];
  resolveNext: (p: Page<SearchHit>) => void;
  rejectLast: (why: string) => void;
} {
  const held: {
    resolve: (p: Page<SearchHit>) => void;
    reject: (why: string) => void;
  }[] = [];
  const d = desktop({
    hylla_search: () =>
      new Promise<Page<SearchHit>>((resolve, reject) =>
        held.push({ resolve, reject }),
      ),
  });
  return {
    client: d.client,
    calls: () => d.calls("hylla_search").map((c) => c.query as SearchQuery),
    resolveNext: (p) => held.shift()?.resolve(p),
    rejectLast: (why) => held.pop()?.reject(why),
  };
}

describe("SearchRunner debounce", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("coalesces a burst of submits into ONE fetch of the last query", () => {
    const { client, calls } = searchDesktop();
    const runner = new SearchRunner(client, () => {}, 250);
    runner.submit(params("a"));
    runner.submit(params("ab"));
    runner.submit(params("abc"));
    expect(calls()).toHaveLength(0); // nothing before the debounce elapses
    vi.advanceTimersByTime(250);
    expect(calls()).toHaveLength(1);
    expect(calls()[0].query).toBe("abc");
  });

  it("an empty/whitespace query fires no request and resets to idle", () => {
    const { client, calls } = searchDesktop();
    const states: SearchState[] = [];
    const runner = new SearchRunner(client, (s) => states.push(s), 250);
    runner.submit(params("   "));
    vi.advanceTimersByTime(250);
    expect(calls()).toHaveLength(0);
    expect(states[states.length - 1]).toEqual(IDLE_SEARCH_STATE);
  });
});

describe("SearchRunner cancel-on-retype", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("discards a stale in-flight response when a newer query supersedes it", async () => {
    const { client, calls, resolveNext } = searchDesktop();
    let last: SearchState = IDLE_SEARCH_STATE;
    const runner = new SearchRunner(client, (s) => (last = s), 250);

    runner.submit(params("stale"));
    vi.advanceTimersByTime(250); // "stale" fetch now in flight (pending)
    runner.submit(params("fresh"));
    vi.advanceTimersByTime(250); // "fresh" fetch now in flight (aborts "stale")
    expect(calls().map((c) => c.query)).toEqual(["stale", "fresh"]);

    // Resolve the STALE request first: its result must be discarded (aborted).
    resolveNext(page([hit("STALE_HIT")], null, false));
    await flush();
    expect(last.hits).toHaveLength(0);

    // Resolve the FRESH request: it wins.
    resolveNext(page([hit("FRESH_HIT")], null, false));
    await flush();
    expect(last.hits.map((h) => h.id)).toEqual(["FRESH_HIT"]);
    expect(last.query).toBe("fresh");
  });
});

describe("SearchRunner pagination (no silent caps)", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("appends the next cursor page and threads `after`; drained page nulls load-more", async () => {
    const { client, calls, resolveNext } = searchDesktop();
    let last: SearchState = IDLE_SEARCH_STATE;
    const runner = new SearchRunner(client, (s) => (last = s), 250);

    runner.submit(params("q"));
    vi.advanceTimersByTime(250);
    resolveNext(page([hit("a"), hit("b")], "cursor:20", true));
    await flush();
    expect(last.hits.map((h) => h.id)).toEqual(["a", "b"]);
    expect(last.nextCursor).toBe("cursor:20"); // truncated ⇒ walkable
    expect(last.truncated).toBe(true);

    runner.loadMore();
    expect(calls()).toHaveLength(2);
    expect(calls()[1].after).toBe("cursor:20"); // threads the exact cursor
    resolveNext(page([hit("c")], null, false));
    await flush();
    expect(last.hits.map((h) => h.id)).toEqual(["a", "b", "c"]); // appended
    expect(last.nextCursor).toBeNull(); // drained ⇒ no more load-more
  });

  it("loadMore is a no-op with no cursor", () => {
    const { client, calls } = searchDesktop();
    const runner = new SearchRunner(client, () => {}, 250);
    runner.loadMore();
    expect(calls()).toHaveLength(0);
  });
});

describe("SearchRunner error surfacing", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("a rejected search sets status=error with the message", async () => {
    const { client, rejectLast } = searchDesktop();
    let last: SearchState = IDLE_SEARCH_STATE;
    const runner = new SearchRunner(client, (s) => (last = s), 250);
    runner.submit(params("boom"));
    vi.advanceTimersByTime(250);
    rejectLast("backend exploded");
    await flush();
    expect(last.status).toBe("error");
    // The desktop answered: nothing says it could not be reached.
    expect(last.error?.title).toBe("Search was refused");
    expect(last.error?.next).not.toMatch(/Restart/);
    expect(last.error?.detail).toBe("backend exploded");
  });
});

/**
 * Locks the user-facing copy: a reader must be told what happened and what to
 * do, and must never be shown transport jargon FIRST. The measured symptom the
 * old copy produced — `invoke hylla_search failed` as the whole message — is
 * asserted absent from every acted-on line.
 */
describe("explainSearchFailure copy (RULE ZERO)", () => {
  it("a Tauri invoke rejection names an action, not the command", () => {
    const f = explainSearchFailure(
      new HyllaClientError("tauri", "invoke hylla_search failed"),
    );
    expect(f.title).toBe("Search did not run");
    expect(f.what).not.toContain("invoke");
    expect(f.next).toMatch(/Restart Hylla/);
    // Jargon survives, but only behind the disclosure.
    expect(f.detail).toBe("invoke hylla_search failed");
  });

  it("an unreachable backend says so and tells the reader to check it", () => {
    const f = explainSearchFailure(
      new HyllaClientError(
        "network",
        "request to /search timed out after 10000ms",
      ),
    );
    expect(f.title).toBe("Can't reach Hylla");
    expect(f.what).not.toMatch(/\/search/);
    expect(f.next).toMatch(/running/);
  });

  it("an http refusal carries the status in the acted-on line", () => {
    const f = explainSearchFailure(
      new HyllaClientError("http", "500 /search: boom", { status: 500 }),
    );
    expect(f.title).toBe("Search was refused");
    expect(f.what).toContain("500");
  });

  it("a malformed body is named a bug, not a user mistake", () => {
    const f = explainSearchFailure(
      new HyllaClientError("decode", "malformed JSON from /search"),
    );
    expect(f.title).toBe("Unreadable answer");
    expect(f.next).toMatch(/bug/i);
  });

  it("a non-client throw still yields all four fields", () => {
    const f = explainSearchFailure("kaboom");
    expect(f.title).toBe("Search failed");
    expect(f.what.length).toBeGreaterThan(0);
    expect(f.next.length).toBeGreaterThan(0);
    expect(f.detail).toBe("kaboom");
  });
});

describe("SearchRunner mixed-query guard (honest counts)", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  it("a fresh submit wipes the prior page during its in-flight window (no stale load-more)", async () => {
    const { client, calls, resolveNext } = searchDesktop();
    let last: SearchState = IDLE_SEARCH_STATE;
    const runner = new SearchRunner(client, (s) => (last = s), 250);

    runner.submit(params("q1"));
    vi.advanceTimersByTime(250);
    resolveNext(page([hit("a"), hit("b")], "cursor:20", true));
    await flush();
    expect(last.nextCursor).toBe("cursor:20"); // truncated ⇒ load-more live

    runner.submit(params("q2"));
    vi.advanceTimersByTime(250); // q2 now in flight (loading), q1 page cleared
    expect(last.status).toBe("loading");
    expect(last.hits).toHaveLength(0);
    expect(last.nextCursor).toBeNull();
    expect(last.truncated).toBe(false);
    expect(calls()).toHaveLength(2); // q1 initial + q2 fresh

    runner.loadMore(); // nextCursor null ⇒ must not page q1's cursor while q2 loads
    expect(calls()).toHaveLength(2); // no rogue load-more request

    resolveNext(page([hit("z")], null, false));
    await flush();
    expect(last.hits.map((h) => h.id)).toEqual(["z"]); // only q2's page
  });

  it("an error after prior results wipes hits/cursor so a failed query can't be paged", async () => {
    const { client, calls, resolveNext, rejectLast } = searchDesktop();
    let last: SearchState = IDLE_SEARCH_STATE;
    const runner = new SearchRunner(client, (s) => (last = s), 250);

    runner.submit(params("q1"));
    vi.advanceTimersByTime(250);
    resolveNext(page([hit("a"), hit("b")], "cursor:20", true));
    await flush();
    expect(last.hits).toHaveLength(2);
    expect(last.nextCursor).toBe("cursor:20");

    runner.submit(params("q2"));
    vi.advanceTimersByTime(250);
    rejectLast("backend 500");
    await flush();
    expect(last.status).toBe("error");
    expect(last.hits).toHaveLength(0); // no stale hits behind the alert
    expect(last.nextCursor).toBeNull();
    expect(last.truncated).toBe(false);

    runner.loadMore(); // nextCursor null ⇒ no-op, can't page the failed query
    expect(calls()).toHaveLength(2);
  });
});

describe("SearchRunner limited mark", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => vi.useRealTimers());

  const LIMITED: SearchLimited = {
    reason: "meaning-search-failed",
    kind: "no-vectors",
    cause: "this store serves no vectors",
    message:
      "The meaning search could not run (this store serves no vectors). These are keyword hits. 3 nodes have no vector to search by.",
    not_embedded_yet: 3,
  };

  it("carries the answer's limited mark, and a fresh search clears it", async () => {
    const { client, resolveNext } = searchDesktop();
    let last: SearchState = IDLE_SEARCH_STATE;
    const runner = new SearchRunner(client, (s) => (last = s), 250);

    runner.submit(params("q"));
    vi.advanceTimersByTime(250);
    const limitedAnswer = {
      ...page([hit("A")], null, false),
      limited: LIMITED,
    };
    resolveNext(limitedAnswer);
    await flush();
    expect(last.limited).toEqual(LIMITED);

    runner.submit(params("qq"));
    vi.advanceTimersByTime(250);
    expect(last.limited).toBeNull(); // wiped while the fresh search runs
    resolveNext(page([hit("B")], null, false));
    await flush();
    expect(last.limited).toBeNull();
  });

  it("a failed search carries no limited mark", async () => {
    const { client, resolveNext, rejectLast } = searchDesktop();
    let last: SearchState = IDLE_SEARCH_STATE;
    const runner = new SearchRunner(client, (s) => (last = s), 250);

    runner.submit(params("q"));
    vi.advanceTimersByTime(250);
    const limitedAnswer = {
      ...page([hit("A")], null, false),
      limited: LIMITED,
    };
    resolveNext(limitedAnswer);
    await flush();
    runner.submit(params("qq"));
    vi.advanceTimersByTime(250);
    rejectLast("refused");
    await flush();
    expect(last.status).toBe("error");
    expect(last.limited).toBeNull();
  });
});
