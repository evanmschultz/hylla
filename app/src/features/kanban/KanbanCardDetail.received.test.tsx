// @vitest-environment jsdom

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanFreeCard } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { desktop, type TestDesktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

const CARD = "hylla.work@main/card/view-receipt";
const VISIBLE = "hylla.work@main/comment/visible-to-person";
const BELOW = "hylla.work@main/comment/below-viewport";
const OTHER = "hylla.work@main/comment/to-an-agent";
// This is the proposed wire command, not a call to a nonexistent client API.
const ACK = "hylla_card_viewed";
const observers: Visibility[] = [];

/** Browser geometry is external to jsdom; the component and client stay real. */
class Visibility {
  readonly targets = new Set<Element>();
  constructor(readonly callback: IntersectionObserverCallback) {
    observers.push(this);
  }
  observe(target: Element) {
    this.targets.add(target);
  }
  unobserve(target: Element) {
    this.targets.delete(target);
  }
  disconnect() {
    this.targets.clear();
  }
  takeRecords() {
    return [];
  }
  readonly root = null;
  readonly rootMargin = "0px";
  readonly thresholds = [0];
}

function card(): KanbanFreeCard {
  return {
    id: CARD,
    title: "An addressed card",
    column: "backlog",
    branch: null,
    body: "The person's card text.",
    version: "card-v1",
    author: "orch",
    to: ["orch"],
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    questions: [],
    outcomes: [],
    comments: [
      {
        id: BELOW,
        author: "orch",
        body: "Words below the viewport",
        to: ["developer"],
      },
      {
        id: OTHER,
        author: "orch",
        body: "Visible agent-only words",
        to: ["orch"],
      },
      {
        id: VISIBLE,
        author: "orch",
        body: "Visible addressed words",
        to: ["developer"],
        notify: false,
      },
    ],
  };
}

function view(d: TestDesktop, shown = true, current = card()) {
  return (
    <KanbanCardDetail
      card={current}
      person="developer"
      client={d.client}
      shown={shown}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />
  );
}

function desk() {
  return desktop({
    hylla_kanban_card: () => ({ card: null, free_card: card() }),
    [ACK]: () => ({ received: [VISIBLE] }),
  });
}

function expose() {
  for (const observer of observers) {
    const entries = [...observer.targets].map((target) => {
      const entry = target.closest("[data-entry-id]");
      const id = entry?.getAttribute("data-entry-id");
      const visible = id !== BELOW;
      return {
        target,
        isIntersecting: visible,
        intersectionRatio: visible ? 1 : 0,
      } as IntersectionObserverEntry;
    });
    observer.callback(entries, observer as unknown as IntersectionObserver);
  }
}

beforeEach(() => {
  stubDraftStorage();
  observers.length = 0;
  vi.stubGlobal("IntersectionObserver", Visibility);
  vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("Received means the person viewed the addressed item", () => {
  it("fetching a whole card for a prefetch writes no acknowledgement", async () => {
    const d = desk();
    await d.client.kanbanCard(CARD);
    await d.client.kanbanCard(CARD);
    expect(d.calls("hylla_kanban_card")).toHaveLength(2);
    expect(d.calls(ACK)).toEqual([]);
  });

  it("a mounted but unshown detail writes nothing, even with intersecting geometry", async () => {
    const d = desk();
    render(view(d, false));
    await act(async () => expose());
    expect(d.calls(ACK)).toEqual([]);
  });

  it("a hidden document writes nothing, even with a shown detail and intersecting geometry", async () => {
    vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    const d = desk();
    render(view(d));
    await act(async () => expose());
    expect(d.calls(ACK)).toEqual([]);
  });

  it("folded bodies do not count, even when their headings intersect", async () => {
    const d = desk();
    render(view(d));
    const words = await screen.findByText("Visible addressed words");
    const entry = words.closest("[data-entry-id]")!;
    const fold = entry.querySelector<HTMLButtonElement>(
      "button[aria-expanded]",
    )!;
    fireEvent.click(fold);
    await act(async () => expose());
    expect(d.calls(ACK)).toEqual([]);
  });

  it("cancels a queued view when the panel hides or unmounts", async () => {
    const d = desk();
    const mounted = render(view(d));
    await screen.findByText("Visible addressed words");
    act(() => {
      expose();
      mounted.rerender(view(d, false));
    });
    await act(async () => {});
    expect(d.calls(ACK)).toEqual([]);
    mounted.unmount();
    await act(async () => expose());
    expect(d.calls(ACK)).toEqual([]);
  });

  it("stale or unwritable detail never acknowledges", async () => {
    const d = desk();
    render(
      <KanbanCardDetail
        card={{ ...card(), thread_stale: true }}
        person="developer"
        client={d.client}
        writesOff="Offline"
        onAnswered={vi.fn()}
        onClose={vi.fn()}
        onDeleted={vi.fn()}
        onArchived={vi.fn()}
        onMoved={vi.fn()}
      />,
    );
    await act(async () => expose());
    expect(d.calls(ACK)).toEqual([]);
  });

  it.each([
    "body",
    "title and body",
  ])("acknowledges a question deduplicated into the visible card %s only after shared Details are exposed", async (shared) => {
    const questionId = "hylla.work@main/question/shared-card-words";
    const current = card();
    current.comments = [];
    current.questions = [
      {
        id: questionId,
        author: "orch",
        title: shared === "body" ? null : current.title,
        body: current.body!,
        caused_by: null,
        answers: [],
        to: ["developer"],
      },
    ];
    const d = desktop({
      hylla_kanban_card: () => ({ card: null, free_card: current }),
      [ACK]: () => ({ received: [questionId] }),
    });
    render(view(d, true, current));
    const details = await screen.findByTestId("kanban-card-details");
    const fold = details.querySelector<HTMLButtonElement>(
      "button[aria-expanded]",
    )!;
    expect(fold).not.toBeNull();
    if (fold.getAttribute("aria-expanded") === "true") fireEvent.click(fold);
    expect(fold.getAttribute("aria-expanded")).toBe("false");
    await act(async () => expose());
    expect(d.calls(ACK)).toEqual([]);

    fireEvent.click(fold);
    expect(fold.getAttribute("aria-expanded")).toBe("true");
    await act(async () => expose());
    await waitFor(() =>
      expect(
        d
          .calls(ACK)
          .flatMap((args) => (args.request as { item_ids: string[] }).item_ids),
      ).toContain(questionId),
    );
    expect(
      d
        .calls(ACK)
        .flatMap((args) => (args.request as { item_ids: string[] }).item_ids),
    ).not.toContain(CARD);
  });

  it.each([
    "hide",
    "refresh",
  ])("retries a failed pending acknowledgement after panel %s and remembers only success", async (change) => {
    let reject!: (reason: Error) => void;
    let resolve!: (value: { received: string[] }) => void;
    const first = new Promise<{ received: string[] }>((_resolve, no) => {
      reject = no;
    });
    const retry = new Promise<{ received: string[] }>((yes) => {
      resolve = yes;
    });
    let attempts = 0;
    const d = desktop({
      hylla_kanban_card: () => ({ card: null, free_card: card() }),
      [ACK]: () => (++attempts === 1 ? first : retry),
    });
    const mounted = render(view(d));
    await screen.findByText("Visible addressed words");
    await act(async () => expose());
    await waitFor(() => expect(d.calls(ACK)).toHaveLength(1));
    mounted.rerender(
      view(d, change !== "hide", { ...card(), version: "card-v2" }),
    );
    await act(async () => {
      reject(new Error("receipt transport failed"));
    });
    mounted.rerender(view(d, true, { ...card(), version: "card-v3" }));
    await act(async () => expose());
    await waitFor(() => expect(d.calls(ACK)).toHaveLength(2));
    expect(d.calls(ACK).map((args) => args.request)).toEqual([
      { card_id: CARD, item_ids: [VISIBLE] },
      { card_id: CARD, item_ids: [VISIBLE] },
    ]);
    await act(async () => expose());
    expect(d.calls(ACK)).toHaveLength(2);
    await act(async () => {
      resolve({ received: [VISIBLE] });
    });
    mounted.rerender(view(d, false, { ...card(), version: "card-v4" }));
    mounted.rerender(view(d, true, { ...card(), version: "card-v5" }));
    await act(async () => expose());
    expect(d.calls(ACK)).toHaveLength(2);
  });

  it("acknowledges only exposed addressed items, never every item fetched with the card", async () => {
    const d = desk();
    render(view(d));
    await screen.findByText("Visible addressed words");
    await act(async () => expose());
    await waitFor(() => expect(d.calls(ACK).length).toBeGreaterThan(0));
    const requests = d
      .calls(ACK)
      .map((args) => args.request as { card_id: string; item_ids: string[] });
    expect(requests.every((request) => request.card_id === CARD)).toBe(true);
    const received = requests.flatMap((request) => request.item_ids);
    expect([...new Set(received)]).toEqual([VISIBLE]);
    expect(received).not.toContain(CARD);
    expect(received).not.toContain(BELOW);
    expect(received).not.toContain(OTHER);
  });
});
