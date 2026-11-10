// @vitest-environment jsdom

import { type Answer, desktop } from "@/features/kanban/desktop.test-support";
import type {
  BoardWriteEmbedding,
  KanbanBoardHeader,
  KanbanBoardHeaders,
  KanbanBoardHeadersRequest,
  KanbanCardDetailRequest,
  KanbanCardDetailResponse,
  KanbanCardRead,
  KanbanFreeCard,
  KanbanReceipt,
} from "@/lib/hylla";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  type BoardCopyStore,
  BoardReader,
  type BoardReadState,
} from "./boardReader";
import { applyHeaders, type BoardCopy } from "./boardSync";
import { setLinkStatus } from "./remote/linkStatus";

const POLL = 1000;
const ID = (key: string) => `hylla.work@main/card/${key}`;

/** A card as the desktop's light list carries it: no thread texts. */
function light(key: string, title: string, touched: number): KanbanFreeCard {
  return {
    id: ID(key),
    title,
    column: "todo",
    branch: null,
    body: "",
    attachments: [],
    version: `v${touched}`,
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: touched,
    touched_seq: touched,
    comments: [{ id: `${ID(key)}/c`, author: "orchestrator", body: "" }],
    questions: [],
    outcomes: [],
    thread_held: false,
  };
}

/** Explicit projection at the native header protocol boundary, never a full board reply. */
function header(
  card: KanbanFreeCard,
  revision = card.touched_seq ?? card.updated_seq,
): KanbanBoardHeader {
  return {
    id: card.id,
    title: card.title,
    column: card.column,
    version: card.version,
    run_id: null,
    step_key: null,
    parent: card.parent ?? null,
    author: card.author,
    pinned: card.pinned ?? false,
    manual_order_key: null,
    manual_order_seq: null,
    activity_seq: card.topped_seq,
    created_seq: card.created_seq,
    topped_seq: card.topped_seq,
    updated_seq: card.updated_seq,
    touched_seq: card.touched_seq ?? card.updated_seq,
    kind: card.kind ?? null,
    colour: card.colour ?? null,
    archived: card.archived ?? false,
    comment_count: card.comments.length,
    open_question_count: card.questions.filter((q) => q.answers.length === 0)
      .length,
    attachment_count: card.attachments?.length ?? 0,
    unreceived_count: 0,
    last_other_comment_seq: card.comments.some((c) => c.author !== "developer")
      ? card.updated_seq
      : null,
    last_open_question_seq: card.questions.some((q) => q.answers.length === 0)
      ? card.updated_seq
      : null,
    last_change: revision,
  };
}

function fresh(
  detail: KanbanCardRead,
  token: string,
): KanbanCardDetailResponse {
  return { status: "fresh", token, detail };
}

function backend() {
  const world = {
    at: 1,
    revision: 1,
    store: "store-1",
    cards: new Map<string, KanbanFreeCard>([[ID("k"), light("k", "First", 1)]]),
    changed: new Map<string, number>([[ID("k"), 1]]),
    gone: new Map<string, number>(),
    overlays: [] as KanbanBoardHeaders["settings_overlay"],
    poll: POLL,
    receipts: [] as KanbanReceipt[],
    metadataRevision: 0,
    embeddingRevision: "initial",
  };
  const next: Record<string, Answer[]> = {};
  const once =
    (cmd: string, fallback: Answer): Answer =>
    (args) =>
      (next[cmd]?.shift() ?? fallback)(args);
  const answer = (ask: KanbanBoardHeadersRequest): KanbanBoardHeaders => {
    const reset =
      ask.cursor == null ||
      ask.cursor.store_id !== world.store ||
      ask.cursor.revision > world.revision;
    const since = reset ? 0 : ask.cursor!.revision;
    return {
      reset,
      cursor: { store_id: world.store, revision: world.revision },
      at: world.at,
      headers: [...world.cards.values()]
        .filter((c) => (world.changed.get(c.id) ?? 1) > since)
        .map((c) => header(c, world.changed.get(c.id))),
      removed: reset
        ? []
        : [...world.gone].filter(([, rev]) => rev > since).map(([id]) => id),
      settings_overlay: world.overlays,
      person: "developer",
      columns: [{ name: "todo", position: 0 }],
      recipients_default: [],
      looks: {
        archived_lane_shown: false,
        card_kinds: [],
        entry_labels: [],
        colours: [],
      },
      people: { participants: [], sessions: [], aliases: {} },
    };
  };
  const token = (id = ID("k")) =>
    `${world.store}:${world.changed.get(id)}:metadata-${world.metadataRevision}:embedding-${world.embeddingRevision}:${JSON.stringify(world.overlays)}`;
  const d = desktop({
    hylla_kanban_board_mark: once("hylla_kanban_board_mark", () => ({
      mark: `${world.revision}:${world.embeddingRevision}`,
      embedding_revision: world.embeddingRevision,
    })),
    hylla_kanban_board_headers: once("hylla_kanban_board_headers", (args) =>
      answer(args.request as KanbanBoardHeadersRequest),
    ),
    hylla_board_sync_settings: once("hylla_board_sync_settings", () => ({
      mark_poll_ms: world.poll,
      archived_page_bytes: 262144,
      comment_timeout_ms: 60_000,
    })),
    hylla_kanban_card_detail: once(
      "hylla_kanban_card_detail",
      (args): KanbanCardDetailResponse => {
        const request = args.request as KanbanCardDetailRequest;
        const card = world.cards.get(request.id);
        if (card === undefined) return { status: "missing" };
        const currentToken = token(request.id);
        if (request.if_none_match === currentToken)
          return { status: "unchanged", token: currentToken };
        return fresh(
          {
            card: null,
            free_card: {
              ...card,
              thread_held: true,
              receipts: world.receipts,
              comments: card.comments.map((c) => ({
                ...c,
                body: `the words of ${card.title}`,
                receipts: world.receipts,
                receipts_unavailable: false,
              })),
            },
          },
          currentToken,
        );
      },
    ),
  });
  const changed = (key: string) => {
    world.revision += 1;
    world.changed.set(ID(key), world.revision);
  };
  const write = (key: string, title: string) => {
    world.at += 1;
    world.cards.set(ID(key), light(key, title, world.at));
    changed(key);
  };
  const remove = (key: string) => {
    world.at += 1;
    world.revision += 1;
    world.cards.delete(ID(key));
    world.gone.set(ID(key), world.revision);
  };
  const nextAnswer = (cmd: string, a: Answer) => {
    next[cmd] ??= [];
    next[cmd].push(a);
  };
  return {
    client: d.client,
    world,
    write,
    remove,
    changed,
    token,
    asks: () =>
      d
        .calls("hylla_kanban_board_headers")
        .map(
          (a) =>
            (a.request as KanbanBoardHeadersRequest).cursor?.revision ?? null,
        ),
    requests: () =>
      d
        .calls("hylla_kanban_board_headers")
        .map((a) => a.request as KanbanBoardHeadersRequest),
    details: () =>
      d
        .calls("hylla_kanban_card_detail")
        .map((a) => a.request as KanbanCardDetailRequest),
    cardReads: () => d.calls("hylla_kanban_card_detail").length,
    failOnce: (cmd: string, why: unknown) =>
      nextAnswer(cmd, () => {
        throw why;
      }),
    nextAnswer,
    answer,
  };
}

function watching(reader: BoardReader, intervalMs?: number) {
  const seen: BoardReadState[] = [];
  const stop = reader.watch((s) => seen.push(s), intervalMs);
  const last = () => seen[seen.length - 1];
  return { seen, stop, last };
}

const titles = (s: BoardReadState) => s.board?.free_cards.map((c) => c.title);

describe("header detail cache", () => {
  afterEach(() => clearMocks());
  it("reopens cached detail immediately and conditionally refreshes comments without a UUID change", async () => {
    const card = light("k", "First", 1);
    const h: KanbanBoardHeader = {
      id: card.id,
      title: card.title,
      column: card.column,
      version: card.version,
      run_id: null,
      step_key: null,
      parent: null,
      author: card.author,
      pinned: false,
      manual_order_key: null,
      manual_order_seq: null,
      activity_seq: 1,
      created_seq: 1,
      topped_seq: 1,
      updated_seq: 1,
      touched_seq: 1,
      kind: null,
      colour: null,
      archived: false,
      comment_count: 1,
      open_question_count: 0,
      attachment_count: 0,
      unreceived_count: 0,
      last_other_comment_seq: 1,
      last_open_question_seq: null,
      last_change: 1,
    };
    const reply: KanbanBoardHeaders = {
      reset: true,
      cursor: { store_id: "s", revision: 1 },
      at: 1,
      headers: [h],
      removed: [],
      settings_overlay: [],
      columns: [{ name: "todo", position: 0 }],
      recipients_default: [],
      looks: {
        archived_lane_shown: false,
        card_kinds: [],
        entry_labels: [],
        colours: [],
      },
      people: { participants: [], sessions: [], aliases: {} },
      person: null,
    };
    let token = "detail-1";
    const requests: unknown[] = [];
    const d = desktop({
      hylla_board_sync_settings: () => ({
        mark_poll_ms: POLL,
        archived_page_bytes: 1000,
        comment_timeout_ms: 1000,
      }),
      hylla_kanban_board_headers: () => reply,
      hylla_kanban_card_detail: (args) => {
        const request = args.request as { if_none_match: string | null };
        requests.push(request);
        return request.if_none_match === token
          ? { status: "unchanged", token }
          : {
              status: "fresh",
              token,
              detail: {
                card: null,
                free_card: {
                  ...card,
                  body: token,
                  thread_held: true,
                  comments: [
                    { id: "same-comment", author: "orch", body: token },
                  ],
                },
              },
            };
      },
    });
    const reader = new BoardReader(d.client);
    await reader.refresh();
    const close = reader.hold(card.id);
    await vi.waitFor(() =>
      expect(reader.current.board?.free_cards[0].comments[0]?.body).toBe(
        "detail-1",
      ),
    );
    close();
    const closeAgain = reader.hold(card.id);
    expect(reader.current.board?.free_cards[0].comments[0].body).toBe(
      "detail-1",
    );
    await vi.waitFor(() => expect(requests).toHaveLength(2));
    expect(requests[1]).toEqual({ id: card.id, if_none_match: "detail-1" });
    closeAgain();
    token = "detail-2";
    const closeThird = reader.hold(card.id);
    expect(reader.current.board?.free_cards[0].comments[0].body).toBe(
      "detail-1",
    );
    await vi.waitFor(() =>
      expect(reader.current.board?.free_cards[0].comments[0].body).toBe(
        "detail-2",
      ),
    );
    expect(reader.current.board?.free_cards[0]).toMatchObject({
      body: "detail-2",
      version: card.version,
      header: { last_change: 1 },
    });
    expect(requests[2]).toEqual({ id: card.id, if_none_match: "detail-1" });
    closeThird();
  });
});

describe("BoardReader", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    clearMocks();
  });

  it("idle cadences do not fetch headers, publish or save the unchanged board", async () => {
    const b = backend();
    const save = vi.fn(async (_copy: BoardCopy, _savedAt: string) => {});
    const reader = new BoardReader(b.client, {
      load: async () => null,
      save,
    });
    const w = watching(reader, POLL);
    try {
      await vi.advanceTimersByTimeAsync(0);
      const initial = w.last();
      const publications = w.seen.length;
      const headerReads = b.asks().length;
      expect(save).toHaveBeenCalledTimes(1);
      await vi.advanceTimersByTimeAsync(POLL * 5);
      expect({
        headers: b.asks().length - headerReads,
        publications: w.seen.length - publications,
        saves: save.mock.calls.length - 1,
      }).toEqual({ headers: 0, publications: 0, saves: 0 });
      expect(w.last()).toBe(initial);

      b.write("k", "Changed");
      await vi.advanceTimersByTimeAsync(POLL);
      expect(titles(w.last())).toEqual(["Changed"]);
      expect(b.asks()).toHaveLength(headerReads + 1);
      expect(save).toHaveBeenCalledTimes(2);
    } finally {
      w.stop();
    }
  });

  it("invalidates receipt-only detail conditionally on reopen without changing graph identity", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const before = w.last().board?.free_cards[0];
    expect(before?.comments[0].body).toBe("the words of First");
    const initialToken = b.token();
    release();
    const receipt: KanbanReceipt = {
      to: "builder",
      stage: "received",
      at: "2026-11-06T00:00:00Z",
    };
    b.world.receipts = [receipt];
    b.world.metadataRevision += 1;
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.asks()).toEqual([null, 1]);
    expect(b.cardReads()).toBe(1);
    expect(w.last().board?.free_cards[0]).toMatchObject({
      header_only: true,
      comments: [],
    });
    const close = reader.hold(ID("k"));
    expect(w.last().board?.free_cards[0].comments[0].body).toBe(
      "the words of First",
    );
    await vi.advanceTimersByTimeAsync(0);
    expect(b.details()[1]).toEqual({
      id: ID("k"),
      if_none_match: initialToken,
    });
    expect(w.last().board?.free_cards[0]).toMatchObject({
      receipts: [receipt],
      touched_seq: before?.touched_seq,
      version: before?.version,
      comments: [
        {
          body: "the words of First",
          receipts: [receipt],
          receipts_unavailable: false,
        },
      ],
    });
    close();
    b.world.receipts = [];
    b.world.metadataRevision += 1;
    const closeAgain = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().board?.free_cards[0]).toMatchObject({
      receipts: [],
      comments: [{ receipts: [], body: "the words of First" }],
    });
    closeAgain();
    const unchanged = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(b.details()[3]).toEqual({ id: ID("k"), if_none_match: b.token() });
    expect(w.last().board?.free_cards[0].comments[0].body).toBe(
      "the words of First",
    );
    unchanged();
    w.stop();
  });

  it("polls headers with the held cursor at the declared cadence while nothing changes", async () => {
    const b = backend();
    b.world.poll = 2500;
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);
    expect(titles(w.last())).toEqual(["First"]);
    expect(w.last().board?.free_cards[0].thread_held).toBe(false);

    await vi.advanceTimersByTimeAsync(2500 * 4);

    expect(b.asks()).toEqual([null, 1, 1, 1, 1]);
    expect(b.requests()[1]).toEqual({
      cursor: { store_id: "store-1", revision: 1 },
    });
    expect(reader.current.reads).toBe(5);
    w.stop();
  });

  it("after a write asks only for what changed since the copy, and after a delete takes the card off", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);

    // Cards are listed in id order, as the desktop lists them.
    b.write("m", "Second card");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(titles(w.last())).toEqual(["First", "Second card"]);
    b.write("k", "First, retitled");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(titles(w.last())).toEqual(["First, retitled", "Second card"]);
    b.remove("m");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(titles(w.last())).toEqual(["First, retitled"]);

    expect(b.asks()).toEqual([null, 1, 2, 3]);
    expect(w.last().stale).toBe(false);
    w.stop();
  });

  it("replaces the copy on a server reset even when its cursor belongs to the same store", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    b.remove("k");
    b.write("j", "Kept");
    b.nextAnswer("hylla_kanban_board_headers", () =>
      b.answer({ cursor: null }),
    );
    await vi.advanceTimersByTimeAsync(POLL);
    expect(titles(w.last())).toEqual(["Kept"]);
    expect(b.asks()).toEqual([null, 1]);
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.asks()).toEqual([null, 1, 3]);
    w.stop();
  });

  it("refuses a delta for another store and retains the last matched copy", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    await reader.refresh();
    b.nextAnswer(
      "hylla_kanban_board_headers",
      (args) =>
        ({
          ...b.answer(args.request as KanbanBoardHeadersRequest),
          reset: false,
          cursor: { store_id: "wrong-store", revision: 2 },
        }) satisfies KanbanBoardHeaders,
    );
    expect(await reader.refresh()).toBe(false);
    expect(titles(reader.current)).toEqual(["First"]);
    expect(reader.current.error).toContain("does not belong to the held store");
    expect(await reader.refresh()).toBe(true);
    expect(b.asks()).toEqual([null, 1, 1]);
  });

  it("accepts the server reset when the held cursor is ahead of its revision", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    await reader.refresh();
    b.write("k", "Before reset");
    await reader.refresh();
    b.world.revision = 1;
    b.world.at = 1;
    b.world.cards = new Map([[ID("z"), light("z", "After reset", 1)]]);
    expect(await reader.refresh()).toBe(true);
    expect(titles(reader.current)).toEqual(["After reset"]);
    expect(b.asks()).toEqual([null, 1, 2]);
    await reader.refresh();
    expect(b.asks()).toEqual([null, 1, 2, 1]);
  });

  it("refresh requests an unchanged cursor, and one asked for during a read runs after it", async () => {
    const b = backend();
    let release: () => void = () => {};
    b.nextAnswer(
      "hylla_kanban_board_headers",
      (args) =>
        new Promise((done) => {
          release = () =>
            done(b.answer(args.request as KanbanBoardHeadersRequest));
        }),
    );
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    reader.refresh();
    await vi.advanceTimersByTimeAsync(POLL * 3);
    expect(b.asks()).toEqual([null]);

    release();
    await vi.advanceTimersByTimeAsync(0);
    expect(b.asks()).toEqual([null, 1]);
    expect(w.last().reads).toBe(2);
    w.stop();
  });

  // A caller that changed the board waits for a read that shows the change;
  // a read already running when it asked may predate it.
  it("refresh settles only once a read begun after it has landed", async () => {
    const b = backend();
    let release: () => void = () => {};
    b.nextAnswer(
      "hylla_kanban_board_headers",
      (args) =>
        new Promise((done) => {
          // Answered as the desktop stood when the read began.
          const before = b.answer(args.request as KanbanBoardHeadersRequest);
          release = () => done(before);
        }),
    );
    const reader = new BoardReader(b.client);
    const w = watching(reader);
    await vi.advanceTimersByTimeAsync(0);

    b.write("k", "After the write");
    let settled: { read: boolean; title?: string } | null = null;
    void reader.refresh().then((read) => {
      settled = { read, title: reader.current.board?.free_cards[0].title };
    });
    release();
    await vi.advanceTimersByTimeAsync(0);
    expect(b.asks()).toEqual([null, 1]);
    expect(settled).toEqual({ read: true, title: "After the write" });
    w.stop();
  });

  it("refresh settles false when its read fails", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    b.failOnce("hylla_kanban_board_headers", "busy");
    expect(await reader.refresh()).toBe(false);
    expect(await reader.refresh()).toBe(true);
  });

  it("two watchers share one header poll at the faster cadence, and read() requests the current cursor", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const page = watching(reader, POLL);
    const notices = watching(reader, POLL * 5);
    await vi.advanceTimersByTimeAsync(POLL * 5);
    expect(b.asks()).toEqual([null, 1, 1, 1, 1, 1]);
    expect(notices.last().board).toBe(page.last().board);
    expect(await reader.read()).toBe(page.last().board);
    expect(b.asks()).toEqual([null, 1, 1, 1, 1, 1, 1]);
    page.stop();
    const before = b.asks().length;
    await vi.advanceTimersByTimeAsync(POLL * 4);
    expect(b.asks().length).toBe(before);
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.asks().length).toBe(before + 1);
    notices.stop();
  });

  // The board page takes the reader's state as it renders and watches once it
  // has drawn; the notices' read() can land in between, with no one watching.
  it("a watcher after a read receives the cached board immediately, then polls its cursor", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    expect(reader.current.board).toBeNull();
    await reader.read();

    const w = watching(reader, POLL);
    expect(titles(w.last())).toEqual(["First"]);
    await vi.advanceTimersByTimeAsync(0);

    expect(b.asks()).toEqual([null, 1]);
    expect(titles(w.last())).toEqual(["First"]);
    w.stop();
  });

  it("a failed read keeps the board, says why and counts a miss; a link drop is no miss", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);

    b.failOnce("hylla_kanban_board_headers", "work.db is locked");
    await vi.advanceTimersByTimeAsync(POLL);
    expect([w.last().error, w.last().misses, titles(w.last())]).toEqual([
      "work.db is locked",
      1,
      ["First"],
    ]);

    b.failOnce(
      "hylla_kanban_board_headers",
      new RemoteNotConnected("hylla_kanban_board_headers"),
    );
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().misses).toBe(1);

    b.write("k", "Lost once");
    b.failOnce("hylla_kanban_board_headers", "busy");
    await vi.advanceTimersByTimeAsync(POLL);
    expect([w.last().error, titles(w.last())]).toEqual(["busy", ["First"]]);
    await vi.advanceTimersByTimeAsync(POLL);
    expect([w.last().error, titles(w.last())]).toEqual([null, ["Lost once"]]);
    w.stop();
  });

  it("a card held open has its whole thread read, read again when it changes, and let go after", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);

    const letGo = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const shown = () => w.last().board?.free_cards[0];
    expect([shown()?.thread_held, shown()?.comments[0].body]).toEqual([
      true,
      "the words of First",
    ]);
    expect(b.cardReads()).toBe(1);

    await vi.advanceTimersByTimeAsync(POLL * 2);
    expect(b.cardReads()).toBe(1);
    b.write("k", "Changed");
    await vi.advanceTimersByTimeAsync(POLL);
    expect([shown()?.title, shown()?.comments[0].body]).toEqual([
      "Changed",
      "the words of Changed",
    ]);
    expect(b.cardReads()).toBe(2);

    letGo();
    b.write("k", "Again");
    await vi.advanceTimersByTimeAsync(POLL);
    expect([b.cardReads(), shown()?.thread_held]).toEqual([2, false]);
    w.stop();
  });

  it("retries an unchanged response that has no cached detail instead of accepting an empty thread", async () => {
    const b = backend();
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    b.nextAnswer(
      "hylla_kanban_card_detail",
      () =>
        ({
          status: "unchanged",
          token: "unheld",
        }) satisfies KanbanCardDetailResponse,
    );
    const close = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().board?.free_cards[0]).toMatchObject({
      header_only: true,
      thread_held: false,
      comments: [],
    });
    expect(warn).toHaveBeenCalledWith(
      expect.stringContaining("Unchanged detail has no cached card"),
    );
    expect(w.last().threadReadSequence).toBe(0);
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.details()).toEqual([
      { id: ID("k"), if_none_match: null },
      { id: ID("k"), if_none_match: null },
    ]);
    expect(w.last().board?.free_cards[0].comments[0].body).toBe(
      "the words of First",
    );
    close();
    w.stop();
  });

  it("a missing conditional detail removes the card and its cached token", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    await reader.refresh();
    const close = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    close();
    b.nextAnswer(
      "hylla_kanban_card_detail",
      () => ({ status: "missing" }) satisfies KanbanCardDetailResponse,
    );
    const missing = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(titles(reader.current)).toEqual([]);
    missing();
    b.changed("k");
    await reader.refresh();
    const reopened = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(b.details()[2]).toEqual({ id: ID("k"), if_none_match: null });
    expect(reader.current.board?.free_cards[0].comments[0].body).toBe(
      "the words of First",
    );
    reopened();
  });

  it("embedding completion refreshes a held pending warning but not an unaffected clean card", async () => {
    const b = backend();
    b.world.cards.set(ID("m"), light("m", "Second", 1));
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    b.nextAnswer("hylla_kanban_card_detail", () =>
      fresh(
        {
          card: null,
          free_card: { ...light("k", "First", 1), thread_held: true },
          embedding_warnings: [
            { node_id: ID("k"), version: null, failure: { kind: "pending" } },
          ],
        },
        b.token(),
      ),
    );
    const releasePending = reader.hold(ID("k"));
    const releaseClean = reader.hold(ID("m"));
    try {
      await vi.advanceTimersByTimeAsync(0);
      expect(b.cardReads()).toBe(2);
      b.world.embeddingRevision = "completed";
      await vi.advanceTimersByTimeAsync(POLL);
      expect(b.details().slice(2)).toEqual([
        { id: ID("k"), if_none_match: null },
      ]);
      expect(
        w.last().board?.free_cards.find((card) => card.id === ID("k"))
          ?.embedding_warnings,
      ).toEqual([]);
      expect(w.last().threadReads.has(ID("m"))).toBe(true);
    } finally {
      releasePending();
      releaseClean();
      w.stop();
    }
  });

  it("rereads an open warning when only meaning-search status changes", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const warning: BoardWriteEmbedding = {
      node_id: ID("k"),
      version: 1,
      failure: { kind: "failed", reason: "Provider unavailable" },
    };
    b.nextAnswer("hylla_kanban_card_detail", () =>
      fresh(
        {
          card: null,
          free_card: { ...light("k", "First", 1), thread_held: true },
          embedding_warnings: [warning],
        },
        b.token(),
      ),
    );
    const letGo = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().board?.free_cards[0].embedding_warnings).toEqual([warning]);
    b.world.embeddingRevision = "repaired";
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.cardReads()).toBe(2);
    expect(b.details()[1]).toEqual({ id: ID("k"), if_none_match: null });
    expect(b.asks()).toEqual([null, 1]);
    expect([b.world.at, b.world.revision]).toEqual([1, 1]);
    expect(w.last().board?.free_cards[0].embedding_warnings).toEqual([]);
    expect(w.last().board?.free_cards[0].version).toBe("v1");
    letGo();
    w.stop();
  });

  // The stub isolates scheduling; the paired Rust measurement owns adapter evidence.
  it("rereads both held warnings on the next revision-only cadence, then polls headers without refetching details", async () => {
    const b = backend();
    b.world.cards.set(ID("m"), light("m", "Second", 1));
    b.world.embeddingRevision = "failure-b";
    const calls: string[] = [];
    const warning = (key: string): BoardWriteEmbedding => ({
      node_id: ID(key),
      version: 1,
      failure: { kind: "declaration", reason: "Missing model declaration" },
    });
    const catchups: KanbanBoardHeaders[] = [];
    for (let turn = 0; turn < 6; turn += 1) {
      b.nextAnswer("hylla_kanban_board_mark", () => {
        calls.push("mark");
        return {
          mark: `${b.world.revision}:${b.world.embeddingRevision}`,
          embedding_revision: b.world.embeddingRevision,
        };
      });
      b.nextAnswer("hylla_kanban_board_headers", (args) => {
        calls.push("headers");
        const reply = b.answer(args.request as KanbanBoardHeadersRequest);
        catchups.push(reply);
        return reply;
      });
    }
    for (let read = 0; read < 4; read += 1) {
      b.nextAnswer("hylla_kanban_card_detail", (args) => {
        const request = args.request as KanbanCardDetailRequest;
        const card = b.world.cards.get(request.id);
        if (!card) throw new Error("missing held fixture card");
        calls.push(`detail:${request.id}`);
        const token = b.token(request.id);
        if (request.if_none_match === token)
          return { status: "unchanged", token };
        if (request.id === ID("k"))
          b.world.embeddingRevision = "failure-a-and-b";
        return fresh(
          {
            card: null,
            free_card: { ...card, thread_held: true },
            embedding_warnings: [warning(request.id === ID("k") ? "k" : "m")],
          },
          token,
        );
      });
    }
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const baseline = catchups[0];
    expect(calls).toEqual(["mark", "headers"]);
    const releaseA = reader.hold(ID("k"));
    const releaseB = reader.hold(ID("m"));
    await vi.advanceTimersByTimeAsync(0);
    const heldBefore = w.last().board?.free_cards;
    expect(heldBefore?.map((card) => card.embedding_warnings)).toEqual([
      [warning("k")],
      [warning("m")],
    ]);
    expect([b.world.at, b.world.revision]).toEqual([1, 1]);
    expect([b.asks(), b.cardReads()]).toEqual([[null], 2]);
    expect(calls).toEqual([
      "mark",
      "headers",
      `detail:${ID("k")}`,
      `detail:${ID("m")}`,
    ]);

    // No write, refresh or link event drives this read: only the next timer does.
    await vi.advanceTimersByTimeAsync(POLL - 1);
    expect(calls).toHaveLength(4);
    expect([b.asks(), b.cardReads()]).toEqual([[null], 2]);
    await vi.advanceTimersByTimeAsync(1);
    expect([b.asks(), b.cardReads()]).toEqual([[null, 1], 4]);
    expect(b.details().slice(2)).toEqual([
      { id: ID("k"), if_none_match: null },
      { id: ID("m"), if_none_match: null },
    ]);
    expect(calls.slice(4)).toEqual([
      "mark",
      "headers",
      `detail:${ID("k")}`,
      `detail:${ID("m")}`,
    ]);
    expect(catchups[1]).toMatchObject({
      reset: false,
      at: baseline.at,
      cursor: baseline.cursor,
      headers: [],
      removed: [],
    });
    expect([b.world.at, b.world.revision]).toEqual([1, 1]);
    expect(w.last().board?.free_cards).toEqual(heldBefore);
    expect(w.last().board?.free_cards.map((card) => card.version)).toEqual([
      "v1",
      "v1",
    ]);
    expect(w.last().stale).toBe(false);
    expect(w.last().error).toBeNull();

    await vi.advanceTimersByTimeAsync(POLL * 4);
    expect([b.asks(), b.cardReads()]).toEqual([[null, 1, 1, 1, 1, 1], 4]);
    expect(calls.slice(8)).toEqual([
      "mark",
      "headers",
      "mark",
      "headers",
      "mark",
      "headers",
      "mark",
      "headers",
    ]);
    expect(w.last().board?.free_cards).toEqual(heldBefore);
    releaseA();
    releaseB();
    w.stop();
  });

  it.each([
    false,
    true,
  ])("publishes a thread receipt only after the full read, with empty comments %s", async (empty) => {
    const b = backend();
    if (empty) {
      const card = b.world.cards.get(ID("k"));
      if (!card) throw new Error("missing fixture card");
      b.world.cards.set(ID("k"), { ...card, comments: [] });
    }
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    let land = () => {};
    b.nextAnswer(
      "hylla_kanban_card_detail",
      () =>
        new Promise((resolve) => {
          land = () =>
            resolve(
              fresh(
                {
                  card: null,
                  free_card: {
                    ...b.world.cards.get(ID("k"))!,
                    thread_held: true,
                  },
                },
                b.token(),
              ),
            );
        }),
    );
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    land();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.get(ID("k"))).toBeGreaterThan(0);
    release();
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    w.stop();
  });

  it.each([
    "failure",
    "missing",
    "stale",
  ] as const)("does not publish a thread receipt for a %s full read", async (outcome) => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    b.nextAnswer("hylla_kanban_card_detail", () => {
      if (outcome === "failure") throw new Error("thread unavailable");
      if (outcome === "missing")
        return { status: "missing" } satisfies KanbanCardDetailResponse;
      const card = b.world.cards.get(ID("k"));
      return fresh(
        {
          card: null,
          free_card: {
            ...card!,
            version: "older-version",
            thread_held: true,
          },
        },
        "stale-detail",
      );
    });
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    expect(w.last().threadReadSequence).toBe(0);
    if (outcome === "stale") {
      expect(w.last().board?.free_cards[0].header_only).toBe(true);
    }
    release();
    w.stop();
  });

  it.each([
    "wrong-token",
    "stale-cache",
  ] as const)("does not advance readiness for unchanged detail with %s", async (outcome) => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const b = backend();
    const reader = new BoardReader(b.client);
    await reader.refresh();
    const first = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const before = reader.current.threadReadSequence;
    first();
    const token = b.token();
    if (outcome === "stale-cache") {
      b.write("k", "Changed header");
      await reader.refresh();
    }
    b.nextAnswer("hylla_kanban_card_detail", () => ({
      status: "unchanged",
      token: outcome === "wrong-token" ? "not-requested" : token,
    }));
    const second = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(reader.current.threadReads.has(ID("k"))).toBe(false);
    expect(reader.current.threadReadSequence).toBe(before);
    second();
  });

  it("a released pending read cannot advance the sequence or seed the retained cache", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    await reader.refresh();
    let land = () => {};
    b.nextAnswer(
      "hylla_kanban_card_detail",
      () =>
        new Promise((resolve) => {
          land = () =>
            resolve(
              fresh(
                { card: null, free_card: b.world.cards.get(ID("k"))! },
                b.token(),
              ),
            );
        }),
    );
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    release();
    land();
    await vi.advanceTimersByTimeAsync(0);
    expect(reader.current.threadReadSequence).toBe(0);
    expect(reader.current.threadReads.has(ID("k"))).toBe(false);
    const reopen = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(b.details()[1]).toEqual({ id: ID("k"), if_none_match: null });
    expect(reader.current.threadReadSequence).toBe(1);
    reopen();
  });

  it("a completed hold must read again after close and reopen", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const first = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const before = w.last().threadReads.get(ID("k"));
    expect(before).toBeGreaterThan(0);
    first();
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    expect(w.last().threadReadSequence).toBe(before);
    let land = () => {};
    b.nextAnswer(
      "hylla_kanban_card_detail",
      () =>
        new Promise((resolve) => {
          land = () => resolve({ status: "unchanged", token: b.token() });
        }),
    );
    const second = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    land();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.get(ID("k"))).toBeGreaterThan(before ?? 0);
    second();
    w.stop();
  });

  it("a reopened hold stays unread when a pending prior-open response lands first", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const lands: (() => void)[] = [];
    for (let n = 0; n < 2; n += 1) {
      b.nextAnswer(
        "hylla_kanban_card_detail",
        () =>
          new Promise((resolve) => {
            const card = b.world.cards.get(ID("k"));
            lands.push(() =>
              resolve(
                fresh(
                  {
                    card: null,
                    free_card: { ...card!, thread_held: true },
                  },
                  b.token(),
                ),
              ),
            );
          }),
      );
    }
    const first = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    first();
    const second = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(lands).toHaveLength(2);
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    lands[0]();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    lands[1]();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.get(ID("k"))).toBeGreaterThan(0);
    second();
    w.stop();
  });

  it("each new holder waits for a new receipt even when another view holds a complete thread", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const first = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const before = w.last().threadReads.get(ID("k"));
    expect(before).toBeGreaterThan(0);
    let land = () => {};
    b.nextAnswer(
      "hylla_kanban_card_detail",
      () =>
        new Promise((resolve) => {
          land = () =>
            resolve(
              fresh(
                {
                  card: null,
                  free_card: {
                    ...b.world.cards.get(ID("k"))!,
                    thread_held: true,
                  },
                },
                b.token(),
              ),
            );
        }),
    );
    const second = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.get(ID("k"))).toBe(before);
    land();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.get(ID("k"))).toBeGreaterThan(before ?? 0);
    second();
    first();
    w.stop();
  });

  it("a released pending read cannot publish into a reopened hold", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    let land = () => {};
    b.nextAnswer(
      "hylla_kanban_card_detail",
      () =>
        new Promise((resolve) => {
          const old = b.world.cards.get(ID("k"));
          land = () =>
            resolve(
              fresh(
                {
                  card: null,
                  free_card: {
                    ...old!,
                    title: "Old held reply",
                    thread_held: true,
                    comments: [
                      {
                        id: `${ID("k")}/c`,
                        author: "orchestrator",
                        body: "obsolete generation",
                      },
                    ],
                  },
                },
                "old-reply",
              ),
            );
        }),
    );
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    release();
    const reopened = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    land();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().board?.free_cards[0].title).toBe("First");
    expect(w.last().board?.free_cards[0].comments[0].body).toBe(
      "the words of First",
    );
    reopened();
    w.stop();
  });

  it("keeps the earlier thread with newer card fields at the same card version", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const held = w.last().board?.free_cards[0];
    if (!held) throw new Error("missing held fixture card");
    let land = () => {};
    b.nextAnswer(
      "hylla_kanban_card_detail",
      () =>
        new Promise((resolve) => {
          land = () =>
            resolve(
              fresh(
                {
                  card: null,
                  free_card: {
                    ...b.world.cards.get(ID("k"))!,
                    thread_held: true,
                    comments: [
                      {
                        id: `${ID("k")}/new-comment`,
                        author: "orchestrator",
                        body: "the newly read thread",
                      },
                    ],
                  },
                },
                b.token(),
              ),
            );
        }),
    );
    const old = b.world.cards.get(ID("k"));
    if (!old) throw new Error("missing fixture card");
    b.write("k", "After new comment");
    const changed = b.world.cards.get(ID("k"));
    if (!changed) throw new Error("missing changed fixture card");
    b.world.cards.set(ID("k"), {
      ...changed,
      column: "doing",
      version: old.version,
    });
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().board?.free_cards[0]).toMatchObject({
      title: "After new comment",
      column: "doing",
      version: old.version,
      touched_seq: changed.touched_seq,
      thread_held: true,
      questions: held.questions,
      comments: held.comments,
      thread_stale: true,
    });
    expect(b.cardReads()).toBe(2);
    expect(w.last().threadReads.has(ID("k"))).toBe(false);
    land();
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().threadReads.get(ID("k"))).toBeGreaterThan(0);
    expect(w.last().board?.free_cards[0]).toMatchObject({
      title: "After new comment",
      column: "doing",
      comments: [{ body: "the newly read thread" }],
      thread_held: true,
    });
    expect(w.last().board?.free_cards[0]).not.toHaveProperty(
      "thread_stale",
      true,
    );
    release();
    w.stop();
  });

  it.each([
    false,
    true,
  ])("uses the required header revision when detail omits touched_seq=%s", async (missing) => {
    const b = backend();
    b.nextAnswer("hylla_kanban_card_detail", () => {
      const c = b.world.cards.get(ID("k"));
      if (!c) throw new Error("missing fixture card");
      const { touched_seq: _seq, ...withoutSeq } = c;
      return fresh(
        {
          card: null,
          free_card: {
            ...(missing ? withoutSeq : c),
            thread_held: true,
            comments: [
              {
                id: `${ID("k")}/c`,
                author: "orchestrator",
                body: "whole thread",
              },
            ],
          },
        },
        b.token(),
      );
    });
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(b.cardReads()).toBe(1);
    expect(w.last().board?.free_cards[0]).toMatchObject({
      thread_held: true,
      comments: [{ body: "whole thread" }],
    });
    expect(w.last().board?.free_cards[0].thread_stale).not.toBe(true);
    release();
    w.stop();
  });

  it("a different content version keeps new light fields even when both touched seqs match", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const old = b.world.cards.get(ID("k"));
    if (!old) throw new Error("missing fixture card");
    b.world.cards.set(ID("k"), {
      ...old,
      version: "v-new",
      title: "New light title",
    });
    b.changed("k");
    b.nextAnswer("hylla_kanban_card_detail", () =>
      fresh(
        {
          card: null,
          free_card: { ...old, thread_held: true },
        },
        "stale-content-version",
      ),
    );
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().board?.free_cards[0]).toMatchObject({
      title: "New light title",
      version: "v-new",
      touched_seq: old.touched_seq,
      thread_held: true,
      thread_stale: true,
    });
    release();
    w.stop();
  });

  it("retries a failed held thread when only another card changes", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    b.failOnce("hylla_kanban_card_detail", "transport unavailable");
    b.write("k", "Changed after answer");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.cardReads()).toBe(2);
    expect(
      w.last().board?.free_cards.find((c) => c.id === ID("k"))?.thread_stale,
    ).toBe(true);
    b.write("other", "Another card changed");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.cardReads()).toBe(3);
    expect(
      w.last().board?.free_cards.find((c) => c.id === ID("k"))?.comments[0]
        .body,
    ).toBe("the words of Changed after answer");
    release();
    w.stop();
  });

  it("a recovered held thread makes no further reads on unchanged polls", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    b.failOnce("hylla_kanban_card_detail", "transport unavailable");
    b.write("k", "Changed after answer");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.cardReads()).toBe(2);
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.cardReads()).toBe(3);
    expect(w.last().board?.free_cards[0].comments[0].body).toBe(
      "the words of Changed after answer",
    );
    await vi.advanceTimersByTimeAsync(POLL * 4);
    expect(b.cardReads()).toBe(3);
    release();
    w.stop();
  });

  it("retries a failed changed thread even when the next poll's mark is unchanged", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const release = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    b.failOnce("hylla_kanban_card_detail", "transport unavailable");
    b.write("k", "Changed after answer");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.cardReads()).toBe(2);
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().board?.free_cards[0].comments[0].body).toBe(
      "the words of Changed after answer",
    );
    expect(b.cardReads()).toBe(3);
    release();
    w.stop();
  });

  // A card's whole read is on its way while the light list already holds a
  // newer version: the newer card shows, never the older whole one laid over
  // it (an older version and parent shown would send the next change from
  // that older version, and the desktop would refuse it).
  it("a card held open never shows an older whole read over a newer light card", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const letGo = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const shown = () => w.last().board?.free_cards[0];
    expect([shown()?.version, shown()?.thread_held]).toEqual(["v1", true]);

    let land: () => void = () => {};
    b.nextAnswer("hylla_kanban_card_detail", () => {
      const old = light("k", "Obsolete detail", 1);
      return new Promise((resolve) => {
        land = () =>
          resolve(
            fresh(
              {
                card: null,
                free_card: {
                  ...old,
                  thread_held: true,
                  comments: [
                    {
                      id: `${ID("k")}/c`,
                      author: "orchestrator",
                      body: "obsolete words",
                    },
                  ],
                },
              },
              "obsolete-detail",
            ),
          );
      });
    });
    b.write("k", "Changed");
    await vi.advanceTimersByTimeAsync(POLL);
    expect([shown()?.title, shown()?.version]).toEqual(["Changed", "v2"]);
    land();
    await vi.advanceTimersByTimeAsync(0);
    expect([shown()?.title, shown()?.version, shown()?.thread_held]).toEqual([
      "Changed",
      "v2",
      true,
    ]);
    letGo();
    w.stop();
  });

  // While the changed card's whole read is on its way, the card shows its
  // newer version over the thread read before, never "loading": a thread
  // that drops out and comes back is drawn anew, and an answer the person
  // has just given folds away under them.
  it("a card held open keeps the thread read before until its changed card's whole read lands", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const letGo = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const shown = () => w.last().board?.free_cards[0];

    let land: () => void = () => {};
    b.nextAnswer(
      "hylla_kanban_card_detail",
      (args) =>
        new Promise((resolve) => {
          land = () => {
            const card = b.world.cards.get(
              (args.request as KanbanCardDetailRequest).id,
            );
            resolve(
              fresh(
                {
                  card: null,
                  free_card: {
                    ...card!,
                    thread_held: true,
                    comments: card!.comments.map((c) => ({
                      ...c,
                      body: `the words of ${card!.title}`,
                    })),
                  },
                },
                b.token(),
              ),
            );
          };
        }),
    );
    b.write("k", "Changed");
    await vi.advanceTimersByTimeAsync(POLL);
    expect([
      shown()?.title,
      shown()?.version,
      shown()?.thread_held,
      shown()?.comments[0].body,
    ]).toEqual(["Changed", "v2", true, "the words of First"]);
    land();
    await vi.advanceTimersByTimeAsync(0);
    expect([
      shown()?.title,
      shown()?.version,
      shown()?.thread_held,
      shown()?.comments[0].body,
    ]).toEqual(["Changed", "v2", true, "the words of Changed"]);
    letGo();
    w.stop();
  });

  it("a card held open keeps its latest whole read when an earlier one lands after it", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const letGo = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    const shown = () => w.last().board?.free_cards[0];

    // The read for the second version is slow; the one for the third is not.
    let land: () => void = () => {};
    b.nextAnswer("hylla_kanban_card_detail", () => {
      const card = b.world.cards.get(ID("k"));
      return new Promise((resolve) => {
        land = () =>
          resolve(
            fresh(
              {
                card: null,
                free_card: {
                  ...card!,
                  thread_held: true,
                  comments: card!.comments.map((c) => ({
                    ...c,
                    body: "old words",
                  })),
                },
              },
              "old-second-version",
            ),
          );
      });
    });
    b.write("k", "Second");
    await vi.advanceTimersByTimeAsync(POLL);
    b.write("k", "Third");
    await vi.advanceTimersByTimeAsync(POLL);
    expect([shown()?.title, shown()?.comments[0].body]).toEqual([
      "Third",
      "the words of Third",
    ]);
    const receipt = w.last().threadReads.get(ID("k"));
    expect(receipt).toBeGreaterThan(0);
    land();
    await vi.advanceTimersByTimeAsync(0);
    expect([
      shown()?.title,
      shown()?.version,
      shown()?.comments[0].body,
    ]).toEqual(["Third", "v3", "the words of Third"]);
    expect(w.last().threadReads.get(ID("k"))).toBe(receipt);
    letGo();
    w.stop();
  });

  // The desktop shows a decision its settings hold before the card's own row
  // has it: the card comes back decided at the same seq. The card held open
  // is read whole again, or its thread would still show the ask.
  it("a card held open is read again when it reads differently at the same seq", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const letGo = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(b.cardReads()).toBe(1);

    const card = b.world.cards.get(ID("k"));
    if (card === undefined) throw new Error("no card");
    b.world.cards.set(ID("k"), {
      ...card,
      column: "done",
      body: "Approved: 1 change applied.",
    });
    // The settings overlay changes without a graph write or cursor change.
    b.world.overlays = [
      { id: ID("k"), column: "done", answered_question_count: 0 },
    ];
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.cardReads()).toBe(2);
    const shown = w.last().board?.free_cards[0];
    expect([shown?.column, shown?.body, shown?.thread_held]).toEqual([
      "done",
      "Approved: 1 change applied.",
      true,
    ]);

    // An unchanged overlay does not invalidate detail again.
    await vi.advanceTimersByTimeAsync(POLL);
    expect(b.cardReads()).toBe(2);
    letGo();
    w.stop();
  });

  it("a saved copy shows at once, marked stale, until it matches the desktop; then it is saved again", async () => {
    const b = backend();
    // Saved at write 1; the desktop moved on while this device was away.
    const saved: BoardCopy = applyHeaders(null, {
      ...b.answer({ cursor: null }),
      headers: [header(light("k", "Saved title", 1))],
    });
    b.write("k", "First");
    const saves: string[][] = [];
    const store: BoardCopyStore = {
      load: async () => ({ copy: saved, savedAt: "2026-10-12T08:00:00Z" }),
      save: async (copy) => {
        saves.push(Object.values(copy.free).map((c) => c.title));
      },
    };
    b.failOnce("hylla_board_sync_settings", new RemoteNotConnected("x"));
    b.failOnce("hylla_kanban_board_headers", new RemoteNotConnected("x"));
    const reader = new BoardReader(b.client, store);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    expect([titles(w.last()), w.last().stale, w.last().savedAt]).toEqual([
      ["Saved title"],
      true,
      "2026-10-12T08:00:00Z",
    ]);
    expect(w.last().error).not.toBeNull();

    // The link comes back: what changed is read at once.
    setLinkStatus("live");
    await vi.advanceTimersByTimeAsync(0);
    expect([titles(w.last()), w.last().stale]).toEqual([["First"], false]);
    expect(saves).toEqual([["First"]]);
    setLinkStatus("connecting");
    w.stop();
  });

  it("a link lost after the board matched marks it stale, until it matches again", async () => {
    const b = backend();
    setLinkStatus("live");
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().stale).toBe(false);

    setLinkStatus("lost");
    expect([w.last().stale, titles(w.last())]).toEqual([true, ["First"]]);
    b.failOnce("hylla_kanban_board_headers", new RemoteNotConnected("x"));
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().stale).toBe(true);

    b.write("k", "Changed while away");
    setLinkStatus("live");
    await vi.advanceTimersByTimeAsync(0);
    expect([w.last().stale, titles(w.last())]).toEqual([
      false,
      ["Changed while away"],
    ]);
    setLinkStatus("connecting");
    w.stop();
  });

  it("a store that refuses says why on the board, until a save lands", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const b = backend();
    let refuse = true;
    const store: BoardCopyStore = {
      load: async () => {
        throw new Error("This phone keeps no board while away: unreadable");
      },
      save: async () => {
        if (refuse) throw new Error("disk full");
      },
    };
    const reader = new BoardReader(b.client, store);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().keepProblem).toBe("disk full");
    expect(titles(w.last())).toEqual(["First"]);

    refuse = false;
    b.write("k", "Saved now");
    await vi.advanceTimersByTimeAsync(POLL);
    expect(w.last().keepProblem).toBeNull();
    w.stop();
  });

  it("a desktop that does not answer the changes read says to update it, not only that it is undeclared", async () => {
    const b = backend();
    const refused =
      '"hylla_kanban_board_headers" is not declared in Settings > Pairing > What the phone may start';
    b.failOnce("hylla_kanban_board_headers", refused);
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    expect(w.last().error).toContain("Update Hylla on your computer");
    expect(w.last().error).toContain(refused);
    w.stop();
  });

  it("a copy from another store resets headers and discards cached detail", async () => {
    const b = backend();
    const reader = new BoardReader(b.client);
    const w = watching(reader, POLL);
    await vi.advanceTimersByTimeAsync(0);
    const close = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    close();
    b.world.store = "store-2";
    b.world.cards = new Map([[ID("z"), light("z", "Elsewhere", 1)]]);
    b.world.at = 1;
    b.world.revision = 1;
    await vi.advanceTimersByTimeAsync(POLL);
    expect(titles(w.last())).toEqual(["Elsewhere"]);
    expect(b.requests()[1]).toEqual({
      cursor: { store_id: "store-1", revision: 1 },
    });
    b.write("k", "New store card");
    await vi.advanceTimersByTimeAsync(POLL);
    const reopen = reader.hold(ID("k"));
    await vi.advanceTimersByTimeAsync(0);
    expect(b.details()[1]).toEqual({ id: ID("k"), if_none_match: null });
    expect(
      w.last().board?.free_cards.find((c) => c.id === ID("k"))?.comments[0]
        .body,
    ).toBe("the words of New store card");
    reopen();
    w.stop();
  });
});
