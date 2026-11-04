// @vitest-environment jsdom

import {
  answerAttachments,
  FakeAttachments,
} from "@/features/attachments/attachmentBoundary.test-support";
import { readFieldDraft } from "@/lib/fieldDraft";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanFreeCard } from "@/lib/hylla";
import { RemoteError } from "@/lib/remote/rpcClient";
import { useWorkingFolder } from "@/lib/workingFolder";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SendRefused } from "./Composer";
import { type Answer, desktop } from "./desktop.test-support";
import { commentDraftKey, KanbanCardDetail } from "./KanbanCardDetail";
import { openPinnedBox } from "./pinnedBox.test-support";

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

beforeEach(() => {
  stubDraftStorage();
  useWorkingFolder.getState().set("/work/hylla/app");
  Element.prototype.scrollIntoView = () => {};
  vi.stubGlobal(
    "ResizeObserver",
    class {
      observe(): void {}
      unobserve(): void {}
      disconnect(): void {}
    },
  );
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
  useWorkingFolder.getState().set(null);
});

const CARD = "hylla.work@main/card/recheck";
const FOLDER = "/work/hylla/.hylla/attachments";
const SAVED_WORDS = "This was already saved.";
const FIRST = "First words.";
const SECOND = "Other words.";
const NO_REPLY = "No reply yet";
const nodeOf = (key: string) => `hylla.work@main/comment/${key}`;

function boardCard(over: Partial<KanbanFreeCard> = {}): KanbanFreeCard {
  return {
    id: CARD,
    title: "Re-check",
    column: "waiting_on_human",
    branch: null,
    body: "The card's own words.",
    version: "v1",
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: 1,
    comments: [],
    questions: [],
    outcomes: [],
    to: ["lead"],
    ...over,
  };
}
interface SentComment {
  key: string;
  text: string;
  to: string[];
  attachments?: string[];
}
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((r) => {
    resolve = r;
  });
  return { promise, resolve };
}
function commentDesk({
  lostReplies = 1,
  more = {},
  held,
}: {
  lostReplies?: number;
  more?: Record<string, Answer>;
  held?: Record<number, Promise<unknown>>;
} = {}) {
  const saved: string[] = [];
  const nodes = new Map<string, string>();
  const files = new FakeAttachments("/work/hylla", true);
  let calls = 0;
  const d = desktop({
    hylla_card_comment: async ({ request }) => {
      const r = request as SentComment;
      calls += 1;
      const mine = calls;
      const already = nodes.get(r.key);
      if (already !== undefined) {
        throw { error: SAVED_WORDS, already_saved: true, node_id: already };
      }
      nodes.set(r.key, nodeOf(r.key));
      saved.push(r.text);
      if (held?.[mine] !== undefined) await held[mine];
      if (mine <= lostReplies)
        throw new RemoteError("disconnected", "reply lost after commit");
      return {
        node_id: nodeOf(r.key),
        card_id: CARD,
        attached: r.attachments?.length ?? 0,
      };
    },
    ...more,
  });
  answerAttachments(files);
  const sent = () =>
    d.calls("hylla_card_comment").map((c) => c.request as SentComment);
  return {
    client: d.client,
    files,
    saved,
    sent,
    keys: () => sent().map((s) => s.key),
  };
}
type CommentDesk = ReturnType<typeof commentDesk>;
function panel(
  d: CommentDesk,
  card: KanbanFreeCard = boardCard(),
  defaults: readonly string[] = ["lead"],
  start = { reads: 0, misses: 0 },
) {
  const onAnswered = vi.fn();
  const shown = (on: KanbanFreeCard, reads: number, misses: number) => (
    <KanbanCardDetail
      card={on}
      reads={reads}
      misses={misses}
      client={d.client}
      person="developer"
      recipientsDefault={defaults}
      onAnswered={onAnswered}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
    />
  );
  const view = render(shown(card, start.reads, start.misses));
  openPinnedBox();
  return {
    form: screen.getByTestId("kanban-comment-form"),
    onAnswered,
    unmount: view.unmount,
    redraw: (reads: number, misses = 0, on: KanbanFreeCard = card) =>
      view.rerender(shown(on, reads, misses)),
  };
}
const boxOf = (form: HTMLElement) =>
  within(form).getByRole("textbox") as HTMLTextAreaElement;
const write = (form: HTMLElement, words: string) =>
  fireEvent.change(boxOf(form), { target: { value: words } });
const press = (form: HTMLElement) =>
  fireEvent.click(within(form).getByRole("button", { name: "Send comment" }));
async function send(form: HTMLElement, d: CommentDesk): Promise<void> {
  const before = d.sent().length;
  press(form);
  await waitFor(() => expect(d.sent()).toHaveLength(before + 1));
  await within(form).findByRole("button", { name: "Send comment" });
}
async function sendUnanswered(
  form: HTMLElement,
  d: CommentDesk,
  words: string,
): Promise<void> {
  write(form, words);
  await send(form, d);
  await within(form).findByText(NO_REPLY);
}
const alerts = (form: HTMLElement) =>
  within(form)
    .queryAllByRole("alert")
    .map((a) => a.textContent);
const status = () =>
  screen.queryByTestId("kanban-answer-status")?.textContent ?? null;
async function savedClean(form: HTMLElement): Promise<void> {
  await waitFor(() => expect(boxOf(form).value).toBe(""));
  expect(alerts(form)).toEqual([]);
  expect(status()).toBe("Comment saved.");
}
async function addFile(form: HTMLElement, name: string): Promise<void> {
  await within(form).findByText(/Saves to/);
  const input = within(form).getByTestId("add-files-input") as HTMLInputElement;
  Object.defineProperty(input, "files", {
    value: [new File(["png"], name, { type: "image/png" })],
    configurable: true,
  });
  fireEvent.change(input);
  await within(form).findByText(name);
}
function boardOf(
  sent: () => SentComment[],
  only?: (s: SentComment) => boolean,
) {
  return () => ({
    card: null,
    free_card: boardCard({
      comments: sent()
        .filter((s) => (only ? only(s) : true))
        .map((s) => ({
          id: nodeOf(s.key),
          author: "developer",
          body: s.text,
          to: s.to,
        })),
    }),
  });
}
const settle = () => new Promise((r) => setTimeout(r, 50));

describe("what a re-check that found the comment leaves behind", () => {
  it("P02 takes a fresh key for new words and for the same words again", async () => {
    const read = vi.fn((): unknown => null);
    const d = commentDesk({ more: { hylla_kanban_card: () => read() } });
    read.mockImplementation(boardOf(() => d.sent()));
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    redraw(1);
    await savedClean(form);
    write(form, SECOND);
    await send(form, d);
    await savedClean(form);
    write(form, FIRST);
    await send(form, d);
    await savedClean(form);
    const [first, second, third] = d.keys();
    expect(second, "the saved key used again").not.toBe(first);
    expect(third, "the same words after a found send are new").not.toBe(first);
    expect(d.saved).toEqual([FIRST, SECOND, FIRST]);
  });
  it("P06 keeps newer recipients when an older send is found", async () => {
    const read = vi.fn((): unknown => null);
    const d = commentDesk({ more: { hylla_kanban_card: () => read() } });
    read.mockImplementation(boardOf(() => d.sent()));
    const { form, redraw } = panel(d, boardCard({ to: ["lead", "reviewer"] }), [
      "lead",
      "reviewer",
    ]);
    await sendUnanswered(form, d, FIRST);
    fireEvent.click(
      within(form).getByRole("button", { name: "Remove reviewer" }),
    );
    redraw(1);
    await waitFor(() => expect(status()).toBe("Comment saved."));
    await settle();
    expect(boxOf(form).value).toBe(FIRST);
    expect(
      within(form).queryByRole("button", { name: "Remove reviewer" }),
    ).toBeNull();
    expect(
      within(form).getByRole("button", { name: "Remove lead" }),
    ).toBeTruthy();
  });
  it("P07 keeps a newer file and its upload key when an older send is found", async () => {
    const read = vi.fn((): unknown => null);
    const d = commentDesk({ more: { hylla_kanban_card: () => read() } });
    read.mockImplementation(boardOf(() => d.sent()));
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    await addFile(form, "one.png");
    redraw(1);
    await waitFor(() => expect(status()).toBe("Comment saved."));
    expect(within(form).getByText("one.png")).toBeTruthy();
    await addFile(form, "two.png");
    const uploads = d.files.parts.map((p) => p.send);
    expect(uploads).toHaveLength(2);
    expect(uploads[1], "the upload key moved under a held file").toBe(
      uploads[0],
    );
    await send(form, d);
    await savedClean(form);
    const [first, second] = d.sent();
    expect(second.key).not.toBe(first.key);
    expect(second.attachments).toEqual([
      `${FOLDER}/one.png`,
      `${FOLDER}/two.png`,
    ]);
  });
  it("P08 clears the files that went with the send it found", async () => {
    const read = vi.fn((): unknown => null);
    const d = commentDesk({ more: { hylla_kanban_card: () => read() } });
    read.mockImplementation(boardOf(() => d.sent()));
    const { form, redraw } = panel(d);
    write(form, FIRST);
    await addFile(form, "shot.png");
    await send(form, d);
    await within(form).findByText(NO_REPLY);
    redraw(1);
    await savedClean(form);
    expect(within(form).queryByText("shot.png")).toBeNull();
  });
  it("P13 reads no more once a retry of the same words landed", async () => {
    const read = vi.fn(() => ({ card: null, free_card: boardCard() }));
    const d = commentDesk({ more: { hylla_kanban_card: read } });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    await send(form, d);
    await savedClean(form);
    read.mockClear();
    redraw(1);
    await settle();
    expect(read).not.toHaveBeenCalled();
  });
});

describe("what makes a re-check read, and what it believes", () => {
  it("P09 does not believe its own id over different words", async () => {
    const read = vi.fn((): unknown => null);
    const d = commentDesk({ more: { hylla_kanban_card: () => read() } });
    read.mockImplementation(() => ({
      card: null,
      free_card: boardCard({
        comments: d.sent().map((s) => ({
          id: nodeOf(s.key),
          author: "developer",
          body: "Words someone else wrote.",
          to: s.to,
        })),
      }),
    }));
    const { form, onAnswered, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    redraw(1);
    await waitFor(() => expect(read).toHaveBeenCalled());
    await settle();
    expect(boxOf(form).value).toBe(FIRST);
    expect(onAnswered).not.toHaveBeenCalled();
  });
  it("P10 reads when only misses moved", async () => {
    const read = vi.fn(() => ({ card: null, free_card: boardCard() }));
    const d = commentDesk({ more: { hylla_kanban_card: read } });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    redraw(0, 1);
    await waitFor(() => expect(read).toHaveBeenCalled());
  });
  it("P11 does not read with no progress since the send", async () => {
    const read = vi.fn(() => ({ card: null, free_card: boardCard() }));
    const d = commentDesk({ more: { hylla_kanban_card: read } });
    const { form, redraw } = panel(d, boardCard(), ["lead"], {
      reads: 3,
      misses: 2,
    });
    await sendUnanswered(form, d, FIRST);
    redraw(3, 2);
    await settle();
    expect(read).not.toHaveBeenCalled();
  });
  it("P12 a read that finds nothing is no refusal: the same key is tried again", async () => {
    const read = vi.fn(() => ({ card: null, free_card: boardCard() }));
    const d = commentDesk({ more: { hylla_kanban_card: read } });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    redraw(1);
    await waitFor(() => expect(read).toHaveBeenCalled());
    await settle();
    expect(within(form).getByText(NO_REPLY)).toBeTruthy();
    await send(form, d);
    await savedClean(form);
    const [first, second] = d.keys();
    expect(second).toBe(first);
    expect(d.saved).toEqual([FIRST]);
  });
  it("P14 a definite refusal starts no re-check", async () => {
    const read = vi.fn(() => ({ card: null, free_card: boardCard() }));
    const d = commentDesk({
      more: {
        hylla_kanban_card: read,
        hylla_card_comment: () => {
          throw { error: "Refused words." };
        },
      },
    });
    const { form, redraw } = panel(d);
    write(form, FIRST);
    await send(form, d);
    expect(alerts(form).join()).toContain("Comment not saved");
    redraw(1);
    await settle();
    expect(read).not.toHaveBeenCalled();
  });
  it("P15 a declaration refused before the send says not saved, with no write and no re-check", async () => {
    const read = vi.fn(() => ({ card: null, free_card: boardCard() }));
    const d = commentDesk({
      more: {
        hylla_kanban_card: read,
        hylla_board_sync_settings: () => ({
          mark_poll_ms: 1000,
          archived_page_bytes: 262144,
          comment_timeout_ms: 0,
        }),
      },
    });
    const { form, redraw } = panel(d);
    write(form, FIRST);
    press(form);
    await waitFor(() =>
      expect(alerts(form).join()).toContain("Comment not saved"),
    );
    expect(d.sent()).toEqual([]);
    expect(boxOf(form).value).toBe(FIRST);
    redraw(1);
    await settle();
    expect(read).not.toHaveBeenCalled();
  });
  it("P01 a re-check read that fails says so where the person can read it", async () => {
    const read = vi.fn(() => {
      throw "The re-check read failed.";
    });
    const d = commentDesk({ more: { hylla_kanban_card: read } });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    redraw(1);
    await waitFor(() => expect(read).toHaveBeenCalled());
    await settle();
    const opener = within(form).queryByRole("button", { name: /more/i });
    if (opener !== null) fireEvent.click(opener);
    await settle();
    expect(form.textContent).toContain("The re-check read failed.");
  });
});

describe("progress and retry evidence", () => {
  it("rechecks progress observed before a lost reply arrives", async () => {
    const reply = deferred<unknown>();
    const read = vi.fn((): unknown => null);
    const d = commentDesk({
      more: { hylla_kanban_card: () => read() },
      held: { 1: reply.promise },
    });
    read.mockImplementation(boardOf(() => d.sent()));
    const { form, onAnswered, redraw } = panel(d);
    write(form, FIRST);
    press(form);
    await waitFor(() => expect(d.sent()).toHaveLength(1));
    redraw(1);
    expect(read).not.toHaveBeenCalled();
    reply.resolve(undefined);
    await waitFor(() => expect(onAnswered).toHaveBeenCalledTimes(1));
    await savedClean(form);
    expect(read).toHaveBeenCalledTimes(1);
  });

  it("a preflight refusal on retry preserves the earlier uncertain write", async () => {
    let good = true;
    const settings = vi.fn(() => ({
      mark_poll_ms: 1000,
      archived_page_bytes: 262144,
      comment_timeout_ms: good ? 60_000 : 0,
    }));
    const read = vi.fn((): unknown => null);
    const d = commentDesk({
      more: {
        hylla_kanban_card: () => read(),
        hylla_board_sync_settings: settings,
      },
    });
    read.mockImplementation(boardOf(() => d.sent()));
    const { form, onAnswered, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    const before = settings.mock.calls.length;
    good = false;
    press(form);
    await waitFor(() =>
      expect(settings.mock.calls.length).toBeGreaterThan(before),
    );
    await within(form).findByRole("button", { name: "Send comment" });
    expect(alerts(form).join()).not.toContain("Comment not saved");
    expect(within(form).getByText(NO_REPLY)).toBeTruthy();
    expect(d.sent()).toHaveLength(1);
    redraw(1);
    await waitFor(() => expect(onAnswered).toHaveBeenCalledTimes(1));
    await savedClean(form);
  });
});

describe("retry outcomes retain only live uncertainty", () => {
  it("a landed retry removes its confirmation error notice", async () => {
    const read = vi.fn(() => {
      throw "Confirmation read failed.";
    });
    const d = commentDesk({ more: { hylla_kanban_card: read } });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    redraw(1);
    await waitFor(() => expect(read).toHaveBeenCalled());
    fireEvent.click(
      within(form).getByRole("button", { name: "Dismiss this error" }),
    );
    await waitFor(() =>
      expect(alerts(form).join()).toContain("Confirmation read failed."),
    );
    await send(form, d);
    await savedClean(form);
    expect(form.textContent).not.toContain("cannot tell");
    expect(form.textContent).not.toContain("Confirmation read failed.");
  });

  it("a retry validation failure does not disprove an earlier saved write", async () => {
    let calls = 0;
    const read = vi.fn((): unknown => null);
    const d = commentDesk({
      more: {
        hylla_kanban_card: () => read(),
        hylla_card_comment: () => {
          calls += 1;
          if (calls === 1) throw new RemoteError("disconnected", "reply lost");
          throw { error: "The linked file is no longer available." };
        },
      },
    });
    read.mockImplementation(boardOf(() => d.sent().slice(0, 1)));
    const { form, onAnswered, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    await send(form, d);
    expect(alerts(form).join()).not.toContain("Comment not saved");
    expect(within(form).getByText(NO_REPLY)).toBeTruthy();
    const openAlert = within(form)
      .getByRole("alert")
      .cloneNode(true) as HTMLElement;
    for (const folded of openAlert.querySelectorAll("[data-fold-body]"))
      folded.remove();
    expect(openAlert.textContent).toContain(
      "Retry refused: The linked file is no longer available.",
    );
    expect(form.textContent).not.toContain("Retry unchanged: saved once.");
    redraw(1);
    await waitFor(() => expect(onAnswered).toHaveBeenCalledTimes(1));
    await savedClean(form);
  });
});

describe("remaining mutation controls", () => {
  it("matching confirmation restores the card's starting recipients", async () => {
    const read = vi.fn((): unknown => null);
    const d = commentDesk({ more: { hylla_kanban_card: () => read() } });
    read.mockImplementation(boardOf(() => d.sent()));
    const { form, redraw } = panel(d, boardCard({ to: ["lead", "reviewer"] }), [
      "lead",
    ]);
    fireEvent.click(
      within(form).getByRole("button", { name: "Remove reviewer" }),
    );
    await sendUnanswered(form, d, FIRST);
    expect(d.sent()[0].to).toEqual(["lead"]);
    redraw(1);
    await savedClean(form);
    await waitFor(() =>
      expect(
        within(form).getByRole("button", { name: "Remove reviewer" }),
      ).toBeTruthy(),
    );
    expect(
      within(form).getByRole("button", { name: "Remove lead" }),
    ).toBeTruthy();
  });

  it("partly pruned notice keeps its remaining key after effects settle", async () => {
    const pending = deferred<unknown>();
    const read = vi
      .fn()
      .mockImplementationOnce(() => {
        throw "Two pending confirmations.";
      })
      .mockImplementation(() => pending.promise);
    const d = commentDesk({
      lostReplies: 2,
      more: { hylla_kanban_card: read },
    });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    await sendUnanswered(form, d, SECOND);
    redraw(1);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    fireEvent.click(
      within(form).getByRole("button", { name: "Dismiss this error" }),
    );
    await waitFor(() =>
      expect(alerts(form).join()).toContain("Two pending confirmations."),
    );
    await send(form, d);
    await waitFor(() => expect(boxOf(form).value).toBe(""));
    await settle();
    expect(alerts(form).join()).toContain("Two pending confirmations.");
    write(form, FIRST);
    await send(form, d);
    await settle();
    expect(alerts(form)).toEqual([]);
    pending.resolve({ card: null, free_card: boardCard() });
    await settle();
    expect(alerts(form)).toEqual([]);
  });
  it("ordinary no-reply keeps retry guidance without inventing a refused retry", async () => {
    const d = commentDesk();
    const { form } = panel(d);
    await sendUnanswered(form, d, FIRST);
    expect(form.textContent).toContain("Retry unchanged: saved once.");
    expect(form.textContent).not.toContain("Retry refused");
    expect(form.textContent).toContain("Edit first: both may be saved.");
    fireEvent.click(within(form).getByRole("button", { name: "Show more" }));
    expect(form.textContent).toContain("Your text is kept.");
  });

  it("a superseded read rejection cannot attach to the next progress", async () => {
    let reject!: (error: unknown) => void;
    const late = new Promise((_resolve, fail) => {
      reject = fail;
    });
    const read = vi
      .fn()
      .mockImplementationOnce(() => late)
      .mockImplementation(() => ({ card: null, free_card: boardCard() }));
    const d = commentDesk({ more: { hylla_kanban_card: read } });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    redraw(1);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    redraw(2);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    reject("Superseded confirmation failure.");
    await settle();
    const more = within(form).queryByRole("button", { name: /more/i });
    if (more !== null) fireEvent.click(more);
    expect(form.textContent).not.toContain("Superseded confirmation failure.");
    expect(within(form).getAllByRole("alert")).toHaveLength(1);
  });
});

describe("person-facing send guards", () => {
  it.each([
    false,
    true,
  ])("clears the persisted draft after confirmation=%s", async (confirm) => {
    const read = vi.fn((): unknown => null);
    const d = commentDesk({
      lostReplies: confirm ? 1 : 0,
      more: { hylla_kanban_card: () => read() },
    });
    read.mockImplementation(boardOf(() => d.sent()));
    const { form, redraw, unmount } = panel(d);
    write(form, FIRST);
    expect(readFieldDraft(commentDraftKey(CARD))).toBe(FIRST);
    await send(form, d);
    if (confirm) {
      await within(form).findByText(NO_REPLY);
      redraw(1);
    }
    await savedClean(form);
    unmount();
    expect(readFieldDraft(commentDraftKey(CARD))).toBe("");
    const reopened = panel(d);
    expect(boxOf(reopened.form).value).toBe("");
  });
  it.each(["", "   \n  "])("does not send blank words %j", async (words) => {
    const d = commentDesk();
    const { form } = panel(d);
    write(form, words);
    press(form);
    await settle();
    expect(d.sent()).toHaveLength(0);
  });

  it("holds sending while the thread is stale", async () => {
    const d = commentDesk();
    const { form } = panel(d, boardCard({ thread_stale: true }));
    write(form, FIRST);
    press(form);
    await settle();
    expect(d.sent()).toHaveLength(0);
  });

  it("does not send to an empty recipient set", async () => {
    const d = commentDesk();
    const { form } = panel(d);
    write(form, FIRST);
    fireEvent.click(within(form).getByRole("button", { name: "Remove lead" }));
    press(form);
    await settle();
    expect(d.sent()).toHaveLength(0);
  });

  it("keeps one request in flight and sends no invented markup", async () => {
    const reply = deferred<unknown>();
    const d = commentDesk({ lostReplies: 0, held: { 1: reply.promise } });
    const { form } = panel(d);
    write(form, FIRST);
    const sendButton = within(form).getByRole("button", {
      name: "Send comment",
    });
    fireEvent.click(sendButton);
    fireEvent.click(sendButton);
    await waitFor(() => expect(d.sent()).toHaveLength(1));
    expect(form.textContent).toContain("Sending…");
    expect(d.sent()[0]).toEqual({
      card_id: CARD,
      key: d.keys()[0],
      text: FIRST,
      to: ["lead"],
    });
    reply.resolve(undefined);
    await savedClean(form);
    expect(d.sent()).toHaveLength(1);
  });

  it("dismisses an error without changing the kept words", async () => {
    const d = commentDesk();
    const { form } = panel(d);
    await sendUnanswered(form, d, FIRST);
    fireEvent.click(
      within(form).getByRole("button", { name: "Dismiss this error" }),
    );
    await waitFor(() => expect(alerts(form)).toEqual([]));
    expect(boxOf(form).value).toBe(FIRST);
    expect(form.textContent).not.toContain("Comment confirmation failed");
  });

  it("an absent card cannot confirm or discard an attempt", async () => {
    const read = vi.fn(() => ({ card: null, free_card: null }));
    const d = commentDesk({ more: { hylla_kanban_card: read } });
    const { form, redraw, onAnswered } = panel(d);
    await sendUnanswered(form, d, FIRST);
    redraw(1);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    await settle();
    expect(onAnswered).not.toHaveBeenCalled();
    expect(boxOf(form).value).toBe(FIRST);
    expect(within(form).getByText(NO_REPLY)).toBeTruthy();
  });

  it("an empty read retains attempts for a later confirming read", async () => {
    const read = vi.fn((): unknown => ({ card: null, free_card: boardCard() }));
    const d = commentDesk({ more: { hylla_kanban_card: () => read() } });
    const { form, redraw, onAnswered } = panel(d);
    await sendUnanswered(form, d, FIRST);
    redraw(1);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    await settle();
    read.mockImplementation(boardOf(() => d.sent()));
    redraw(2);
    await waitFor(() => expect(onAnswered).toHaveBeenCalledTimes(1));
    await savedClean(form);
  });

  it("an obsolete rejected read cannot change a newer successful send", async () => {
    let reject!: (error: unknown) => void;
    const late = new Promise((_resolve, fail) => {
      reject = fail;
    });
    const read = vi
      .fn()
      .mockImplementationOnce(() => late)
      .mockImplementation(() => ({ card: null, free_card: boardCard() }));
    const reply = deferred<unknown>();
    const d = commentDesk({
      more: { hylla_kanban_card: read },
      held: { 2: reply.promise },
    });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    redraw(1);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    write(form, SECOND);
    press(form);
    await waitFor(() => expect(d.sent()).toHaveLength(2));
    reject("Obsolete read failure.");
    await settle();
    expect(form.textContent).not.toContain("Obsolete read failure.");
    reply.resolve(undefined);
    await savedClean(form);
  });
});

describe("confirmation error ownership", () => {
  it("a good read clears a separate notice even when it finds no saved comment", async () => {
    let broken = true;
    const read = vi.fn(() => {
      if (broken) throw "Separate confirmation failed.";
      return { card: null, free_card: boardCard() };
    });
    const d = commentDesk({ more: { hylla_kanban_card: read } });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    fireEvent.click(
      within(form).getByRole("button", { name: "Dismiss this error" }),
    );
    redraw(1);
    await waitFor(() =>
      expect(alerts(form).join()).toContain("Separate confirmation failed."),
    );
    const confirmation = within(form)
      .getAllByRole("alert")
      .find(
        (alert) =>
          alert.querySelector('[data-slot="alert-title"]')?.textContent ===
          "Comment confirmation failed",
      );
    expect(confirmation).toBeTruthy();
    expect(confirmation?.textContent).toContain(
      "Hylla still cannot tell if an earlier comment was saved.",
    );
    broken = false;
    redraw(2);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    await waitFor(() =>
      expect(alerts(form).join()).not.toContain(
        "Separate confirmation failed.",
      ),
    );
    expect(boxOf(form).value).toBe(FIRST);
    expect(d.sent()).toHaveLength(1);
  });

  it.each([
    "Original send detail.",
    "",
  ])("a confirmation read preserves original send detail %j", async (originalDetail) => {
    let broken = true;
    const read = vi.fn(() => {
      if (broken) throw "Read-only failure detail.";
      return { card: null, free_card: boardCard() };
    });
    let calls = 0;
    const d = commentDesk({
      more: {
        hylla_kanban_card: read,
        hylla_card_comment: () => {
          calls += 1;
          if (calls === 1) throw new RemoteError("disconnected", "reply lost");
          throw { error: "Retry refused.", detail: originalDetail };
        },
      },
    });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    await send(form, d);
    const beforeMore = within(form).queryByRole("button", { name: /more/i });
    if (beforeMore !== null) fireEvent.click(beforeMore);
    expect(form.textContent).toContain(originalDetail);
    redraw(1);
    await waitFor(() =>
      expect(form.textContent).toContain("Read-only failure detail."),
    );
    const refusal = within(form)
      .getAllByRole("alert")
      .find((alert) => alert.textContent?.includes("No reply yet"));
    if (beforeMore === null && refusal !== undefined)
      fireEvent.click(within(refusal).getByRole("button", { name: /more/i }));
    const detailText = refusal?.querySelector("[data-fold-body]")?.textContent;
    expect(detailText).toContain(
      originalDetail === ""
        ? "Read-only failure detail."
        : "Original send detail.\nRead-only failure detail.",
    );
    if (originalDetail === "")
      expect(detailText).not.toContain("\n\nRead-only failure detail.");
    expect(refusal?.querySelector("[data-fold-body]")?.textContent).not.toMatch(
      /null|undefined/,
    );
    broken = false;
    redraw(2);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    await waitFor(() =>
      expect(form.textContent).not.toContain("Read-only failure detail."),
    );
    expect(form.textContent).toContain(originalDetail);
  });
  it("shows one error for its own alert and clears it after a good read", async () => {
    let broken = true;
    const read = vi.fn(() => {
      if (broken) throw "Owned read failed.";
      return { card: null, free_card: boardCard() };
    });
    const d = commentDesk({ more: { hylla_kanban_card: read } });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    redraw(1);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    fireEvent.click(within(form).getByRole("button", { name: /more/i }));
    await waitFor(() =>
      expect(form.textContent).toContain("Owned read failed."),
    );
    expect(within(form).getAllByRole("alert")).toHaveLength(1);
    broken = false;
    redraw(2);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    await waitFor(() =>
      expect(form.textContent).not.toContain("Owned read failed."),
    );
    expect(within(form).getByText(NO_REPLY)).toBeTruthy();
  });

  it("a landed key leaves the other failed confirmation notice intact", async () => {
    const read = vi.fn(() => {
      throw "Two attempts could not be checked.";
    });
    const d = commentDesk({
      lostReplies: 2,
      more: { hylla_kanban_card: read },
    });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    await sendUnanswered(form, d, SECOND);
    redraw(1);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    fireEvent.click(
      within(form).getByRole("button", { name: "Dismiss this error" }),
    );
    await waitFor(() =>
      expect(alerts(form).join()).toContain(
        "Two attempts could not be checked.",
      ),
    );
    await send(form, d);
    await waitFor(() => expect(boxOf(form).value).toBe(""));
    expect(alerts(form).join()).toContain("Two attempts could not be checked.");
    write(form, FIRST);
    await send(form, d);
    await savedClean(form);
    expect(form.textContent).not.toContain(
      "Two attempts could not be checked.",
    );
  });
  it("has no empty More control", () => {
    render(
      <SendRefused
        what="Comment"
        failure={{ message: "", unsure: true }}
        onDismiss={vi.fn()}
      />,
    );
    expect(screen.queryByRole("button", { name: /more/i })).toBeNull();
  });

  it("does not read again after an attempt is confirmed", async () => {
    const read = vi.fn((): unknown => null);
    const d = commentDesk({ more: { hylla_kanban_card: () => read() } });
    read.mockImplementation(boardOf(() => d.sent()));
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    redraw(1);
    await savedClean(form);
    read.mockClear();
    redraw(2);
    await settle();
    expect(read).not.toHaveBeenCalled();
  });

  it("shows a re-check error after its send alert was dismissed", async () => {
    const read = vi.fn(() => {
      throw "Read after dismissal failed.";
    });
    const d = commentDesk({ more: { hylla_kanban_card: read } });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    fireEvent.click(
      within(form).getByRole("button", { name: "Dismiss this error" }),
    );
    redraw(1);
    await waitFor(() =>
      expect(alerts(form).join()).toContain("Read after dismissal failed."),
    );
    expect(boxOf(form).value).toBe(FIRST);
  });

  it("keeps an older re-check error separate from a newer refusal", async () => {
    const read = vi.fn(() => {
      throw "Older confirmation read failed.";
    });
    let calls = 0;
    const d = commentDesk({
      more: {
        hylla_kanban_card: read,
        hylla_card_comment: () => {
          calls += 1;
          if (calls === 1) throw new RemoteError("disconnected", "lost reply");
          throw { error: "Newer comment refused." };
        },
      },
    });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    write(form, SECOND);
    await send(form, d);
    redraw(1);
    await waitFor(() =>
      expect(alerts(form).join()).toContain("Older confirmation read failed."),
    );
    const notices = within(form).getAllByRole("alert");
    expect(notices).toHaveLength(2);
    const refusal = notices.find((notice) =>
      notice.textContent?.includes("Comment not saved"),
    );
    expect(refusal?.textContent).toContain("Newer comment refused.");
    expect(refusal?.textContent).not.toContain(
      "Older confirmation read failed.",
    );
  });

  it("shows an older re-check error after a newer send landed", async () => {
    const read = vi.fn(() => {
      throw "Read after landing failed.";
    });
    const d = commentDesk({ more: { hylla_kanban_card: read } });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    write(form, SECOND);
    await send(form, d);
    await savedClean(form);
    redraw(1);
    await waitFor(() =>
      expect(alerts(form).join()).toContain("Read after landing failed."),
    );
    expect(boxOf(form).value).toBe("");
  });
});

describe("a late read", () => {
  it("does not start a re-check while a newer send is in flight", async () => {
    const reply = deferred<unknown>();
    const read = vi.fn(() => ({ card: null, free_card: boardCard() }));
    const d = commentDesk({
      more: { hylla_kanban_card: read },
      held: { 2: reply.promise },
    });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    write(form, SECOND);
    press(form);
    await waitFor(() => expect(d.sent()).toHaveLength(2));
    redraw(1);
    await settle();
    expect(read).not.toHaveBeenCalled();
    reply.resolve(undefined);
    await savedClean(form);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
  });
  it("P03 does nothing after the form is gone", async () => {
    const late = deferred<unknown>();
    const read = vi.fn(() => late.promise);
    const d = commentDesk({ more: { hylla_kanban_card: read } });
    const { form, onAnswered, redraw, unmount } = panel(d);
    await sendUnanswered(form, d, FIRST);
    redraw(1);
    await waitFor(() => expect(read).toHaveBeenCalled());
    unmount();
    late.resolve(boardOf(() => d.sent())());
    await settle();
    expect(onAnswered).not.toHaveBeenCalled();
  });
  it("P04 does nothing while a newer send is on its way, and the newer send still lands", async () => {
    const late = deferred<unknown>();
    const reply = deferred<unknown>();
    const read = vi.fn(() => late.promise);
    const d = commentDesk({
      more: { hylla_kanban_card: read },
      held: { 2: reply.promise },
    });
    const { form, onAnswered, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    write(form, SECOND);
    redraw(1);
    await waitFor(() => expect(read).toHaveBeenCalled());
    press(form);
    await waitFor(() => expect(d.sent()).toHaveLength(2));
    late.resolve(boardOf(() => d.sent())());
    await settle();
    expect(onAnswered).not.toHaveBeenCalled();
    expect(boxOf(form).value).toBe(SECOND);
    reply.resolve(undefined);
    await savedClean(form);
    const [first, second] = d.keys();
    expect(second).not.toBe(first);
    expect(d.saved).toEqual([FIRST, SECOND]);
  });
});

describe("two sends with no reply", () => {
  it("P05a an unconfirmed older attempt keeps its retry key", async () => {
    const read = vi.fn((): unknown => null);
    const d = commentDesk({
      lostReplies: 2,
      more: { hylla_kanban_card: () => read() },
    });
    read.mockImplementation(
      boardOf(
        () => d.sent(),
        (s) => s.text === SECOND,
      ),
    );
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    await sendUnanswered(form, d, SECOND);
    redraw(1);
    await savedClean(form);
    write(form, FIRST);
    await send(form, d);
    await savedClean(form);
    const keys = d.keys();
    expect(keys[2], "the older words lost their key").toBe(keys[0]);
    expect(d.saved).toEqual([FIRST, SECOND]);
  });
  it("reconciles an older saved attempt after a newer attempt got no reply", async () => {
    const read = vi.fn((): unknown => null);
    const d = commentDesk({
      lostReplies: 2,
      more: { hylla_kanban_card: () => read() },
    });
    const { form, onAnswered, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    await sendUnanswered(form, d, SECOND);
    read.mockImplementation(
      boardOf(
        () => d.sent(),
        (s) => s.text === FIRST,
      ),
    );
    redraw(1);
    await waitFor(() => expect(onAnswered).toHaveBeenCalled());
    expect(boxOf(form).value).toBe(SECOND);
    expect(within(form).getByText(NO_REPLY)).toBeTruthy();
    expect(d.sent()).toHaveLength(2);
  });
  it("one read confirms both attempts and repeating confirmed words uses a fresh key", async () => {
    const read = vi.fn((): unknown => null);
    const d = commentDesk({
      lostReplies: 2,
      more: { hylla_kanban_card: () => read() },
    });
    const { form, onAnswered, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    await sendUnanswered(form, d, SECOND);
    write(form, FIRST);
    read.mockImplementation(boardOf(() => d.sent()));
    redraw(1);
    await savedClean(form);
    expect(onAnswered).toHaveBeenCalledTimes(2);
    expect(read).toHaveBeenCalledTimes(1);
    write(form, FIRST);
    await send(form, d);
    await savedClean(form);
    expect(d.keys()[2]).not.toBe(d.keys()[0]);
    expect(d.saved).toEqual([FIRST, SECOND, FIRST]);
  });

  it("a repeated no-reply retry is confirmed once", async () => {
    const read = vi.fn((): unknown => null);
    const d = commentDesk({
      more: {
        hylla_kanban_card: () => read(),
        hylla_card_comment: () => {
          throw new RemoteError("disconnected", "reply lost");
        },
      },
    });
    const { form, onAnswered, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    await sendUnanswered(form, d, FIRST);
    read.mockImplementation(boardOf(() => d.sent().slice(0, 1)));
    redraw(1);
    await savedClean(form);
    expect(onAnswered).toHaveBeenCalledTimes(1);
    expect(d.keys()[0]).toBe(d.keys()[1]);
    expect(read).toHaveBeenCalledTimes(1);
  });

  it("three held attempts share one read per board progress", async () => {
    const read = vi.fn(() => ({ card: null, free_card: boardCard() }));
    const d = commentDesk({
      lostReplies: 3,
      more: { hylla_kanban_card: read },
    });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    await sendUnanswered(form, d, SECOND);
    await sendUnanswered(form, d, "Third words.");
    redraw(1);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    await settle();
    expect(read).toHaveBeenCalledTimes(1);
  });

  it("older confirmation preserves the fresh upload key after a newer landing", async () => {
    const read = vi.fn((): unknown => null);
    const d = commentDesk({ more: { hylla_kanban_card: () => read() } });
    const { form, onAnswered, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    write(form, SECOND);
    await send(form, d);
    await savedClean(form);
    onAnswered.mockClear();
    read.mockImplementation(
      boardOf(
        () => d.sent(),
        (s) => s.text === FIRST,
      ),
    );
    redraw(1);
    await waitFor(() => expect(onAnswered).toHaveBeenCalledTimes(1));
    write(form, "With a file.");
    await addFile(form, "fresh.png");
    await send(form, d);
    await savedClean(form);
    expect(d.sent()[2].key).toBe(d.files.parts[0].send);
  });

  it("keeps an older attempt eligible after a newer send lands", async () => {
    const read = vi.fn((): unknown => null);
    const d = commentDesk({ more: { hylla_kanban_card: () => read() } });
    const { form, onAnswered, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    write(form, SECOND);
    await send(form, d);
    await savedClean(form);
    onAnswered.mockClear();
    read.mockImplementation(
      boardOf(
        () => d.sent(),
        (s) => s.text === FIRST,
      ),
    );
    redraw(1);
    await waitFor(() => expect(onAnswered).toHaveBeenCalled());
    expect(boxOf(form).value).toBe("");
    expect(d.sent()).toHaveLength(2);
  });
});
