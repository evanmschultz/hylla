import type { KanbanColumn, KanbanFreeCard } from "@/lib/hylla";
import { act, render } from "@testing-library/react";
import { vi } from "vitest";
import { type AnswerDesk, replyDesktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { openPinnedBox } from "./pinnedBox.test-support";

/**
 * A card's comment box and who it goes to, for the recipients' specs: the
 * card and Hylla's own client run for real, and only the desktop answers. A
 * spec using these installs Tauri's IPC mock itself, before any module loads.
 */

export const CARD = "hylla.work@main/card/send";
export const ME = "developer";
export const DEFAULT_TO = ["lead"];

export function boardCard(over: Partial<KanbanFreeCard> = {}): KanbanFreeCard {
  return {
    id: CARD,
    title: "Ship the board",
    column: "todo",
    branch: null,
    body: "",
    version: "v1",
    author: "lead",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 3,
    comments: [
      { id: "c-builder", author: "builder", body: "Built it." },
      { id: "c-mine", author: ME, body: "Thanks." },
      { id: "c-planner", author: "planner", body: "Planned it." },
    ],
    questions: [],
    outcomes: [],
    writers: ["lead", "builder", ME, "planner"],
    // Made for the defaults, as a card made with no one else picked is.
    to: [...DEFAULT_TO],
    ...over,
  };
}

/**
 * The desktop behind Hylla's own client: its comment and reply commands save
 * and are handed what the client sent, field by field, so a test reads who
 * each send went to as the desktop received it.
 */
export function client() {
  const comment = vi.fn(
    (
      _card: string,
      _key: string,
      _text: string,
      _to: string[] | undefined,
      _attachments: string[],
    ) => ({
      node_id: "hylla.work@main/comment/new",
      card_id: CARD,
      attached: 0,
    }),
  );
  const answer = vi.fn<AnswerDesk>(() => ({
    answer_id: "hylla.work@main/answer/new",
    run_id: null,
    step_key: null,
    run_status: null,
  }));
  const d = replyDesktop(answer, undefined, {
    hylla_card_comment: ({ request }) => {
      const r = request as {
        card_id: string;
        key: string;
        text: string;
        to?: string[];
        attachments?: string[];
      };
      return comment(r.card_id, r.key, r.text, r.to, r.attachments ?? []);
    },
  });
  return { client: d.client, comment, answer };
}

export function panel(
  card: KanbanFreeCard,
  c = client(),
  known: {
    participants?: readonly string[];
    aliases?: Record<string, string>;
    defaults?: readonly string[];
    columns?: readonly KanbanColumn[];
  } = {},
) {
  render(
    <KanbanCardDetail
      card={card}
      person={ME}
      recipientsDefault={known.defaults ?? DEFAULT_TO}
      participants={known.participants}
      aliases={known.aliases}
      columns={known.columns}
      client={c.client}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />,
  );
  // The box starts folded; the person opens it to write.
  openPinnedBox();
  return c;
}

let told: (() => void)[] = [];

/** Tells every observer the pinned area was resized, as opening the box does. */
export function opened(): void {
  act(() => {
    for (const tell of told) tell();
  });
}

/** Makes `opened` tell these observers: a stand-in ResizeObserver's own list. */
export function tellOnOpen(tells: (() => void)[]): void {
  told = tells;
}

/** Every observer `pinnedAreaOf` built: what it watches, and whether it let go. */
export const built: { watched: Element[]; gone: boolean }[] = [];

/**
 * A pinned area `room` px tall, under lines 44 px tall, measured as a
 * browser would: jsdom measures nothing and has no ResizeObserver. Each
 * observer is told of a resize as the box opens, as a browser's is.
 * `sendAway`: Send's row not drawn, as at rest with nothing written in a
 * card too short for it (`SEND_ROW_AWAY_AT_REST`).
 */
export function pinnedAreaOf(
  room: number | (() => number),
  { sendAway = false }: { sendAway?: boolean } = {},
): () => void {
  const roomNow = typeof room === "number" ? () => room : room;
  const tells: (() => void)[] = [];
  tellOnOpen(tells);
  built.length = 0;
  vi.stubGlobal(
    "ResizeObserver",
    class {
      seen = { watched: [] as Element[], gone: false };
      constructor(cb: ResizeObserverCallback) {
        tells.push(() => cb([], this as unknown as ResizeObserver));
        built.push(this.seen);
      }
      observe(target: Element) {
        this.seen.watched.push(target);
      }
      unobserve(target: Element) {
        this.seen.watched = this.seen.watched.filter((t) => t !== target);
      }
      disconnect() {
        this.seen.gone = true;
      }
    },
  );
  const height = vi
    .spyOn(HTMLElement.prototype, "offsetHeight", "get")
    .mockImplementation(function (this: HTMLElement) {
      // A phone's tab bar on the page covers none of the area: it is
      // drawn here only to say the page is a phone's.
      if (this.dataset.phoneTabBar !== undefined) return 0;
      return sendAway && this.dataset.composerSendRow !== undefined ? 0 : 44;
    });
  const clientHeight = vi
    .spyOn(HTMLElement.prototype, "clientHeight", "get")
    .mockImplementation(function (this: HTMLElement) {
      return this.dataset.cardDock === undefined ? 0 : roomNow();
    });
  return () => {
    height.mockRestore();
    clientHeight.mockRestore();
  };
}
