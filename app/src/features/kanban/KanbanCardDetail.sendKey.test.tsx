// @vitest-environment jsdom

import {
  answerAttachments,
  FakeAttachments,
} from "@/features/attachments/attachmentBoundary.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type { KanbanFreeCard, LinkCandidates, LinkRequest } from "@/lib/hylla";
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
import { DraftBoard } from "./boardDraft.test-support";
import { type Answer, desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { openPinnedBox } from "./pinnedBox.test-support";

// The card and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock. Installed before any module loads: some ask
// the desktop as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  // Until a test's own desktop answers, a command is refused, never null.
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

/**
 * A comment's send key names one set of words, people and files. A send that
 * got no reply may have been saved, so new words need a new key or the desktop
 * refuses them as saved already. The same words keep their key, so they are
 * never saved twice, and a refusal for those words means they were saved.
 */

beforeEach(() => {
  stubDraftStorage();
  useWorkingFolder.getState().set("/work/hylla/app");
  // jsdom lays out nothing; Radix and cmdk scroll their chosen row into view.
  Element.prototype.scrollIntoView = () => {};
  // cmdk sizes its list by one; jsdom has none.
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
  vi.unstubAllEnvs();
  useWorkingFolder.getState().set(null);
});

const CARD = "hylla.work@main/card/sendkey";
const TARGET = "hylla.work@main/card/target";
const OTHER = "hylla.work@main/card/other";
const ELSEWHERE = "hylla.work@main/comment/from-another-send";
const FOLDER = "/work/hylla/.hylla/attachments";
const SAVED_WORDS =
  "This was already saved. Check the board before sending it again.";

const FIRST = "First words.";
const SECOND = "Other words.";
const NO_REPLY = "No reply yet";

function boardCard(over: Partial<KanbanFreeCard> = {}): KanbanFreeCard {
  return {
    id: CARD,
    title: "Send keys",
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
    // A reply starts with the card's own recipients.
    to: ["lead"],
    ...over,
  };
}

/** One comment as the desktop receives it. */
interface SentComment {
  key: string;
  text: string;
  to: string[];
  attachments?: string[];
  links?: LinkRequest[];
}

/**
 * The desktop's comment command as `card_comment` behaves: a key seen before
 * is refused with the node it saved. The first `lostReplies` comments it saves
 * lose their reply, as a link dropped after the commit does. With `heldFirst`,
 * the first key sent already holds a comment from another send.
 */
function commentDesk({
  lostReplies = 1,
  heldFirst = false,
  more = {},
}: {
  lostReplies?: number;
  heldFirst?: boolean;
  more?: Record<string, Answer>;
} = {}) {
  const saved: string[] = [];
  const nodes = new Map<string, string>();
  const files = new FakeAttachments("/work/hylla", true);
  let calls = 0;
  const d = desktop({
    hylla_card_comment: ({ request }) => {
      const r = request as SentComment;
      calls += 1;
      if (heldFirst && calls === 1) nodes.set(r.key, ELSEWHERE);
      const held = nodes.get(r.key);
      if (held !== undefined) {
        throw { error: SAVED_WORDS, already_saved: true, node_id: held };
      }
      const id = `hylla.work@main/comment/${r.key}`;
      nodes.set(r.key, id);
      saved.push(r.text);
      if (calls <= lostReplies) {
        throw new RemoteError("disconnected", "reply lost after commit");
      }
      return {
        node_id: id,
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
) {
  const onAnswered = vi.fn();
  const shown = (on: KanbanFreeCard, reads = 0) => (
    <KanbanCardDetail
      card={on}
      reads={reads}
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
  const view = render(shown(card));
  openPinnedBox();
  return {
    form: screen.getByTestId("kanban-comment-form"),
    onAnswered,
    redraw: (on: KanbanFreeCard, reads = 0) => view.rerender(shown(on, reads)),
  };
}

function boxOf(form: HTMLElement): HTMLTextAreaElement {
  return within(form).getByRole("textbox") as HTMLTextAreaElement;
}

function write(form: HTMLElement, words: string): void {
  fireEvent.change(boxOf(form), { target: { value: words } });
}

/** Presses Send and waits for that send to end. */
async function send(form: HTMLElement, d: CommentDesk): Promise<void> {
  const before = d.sent().length;
  fireEvent.click(within(form).getByRole("button", { name: "Send comment" }));
  await waitFor(() => expect(d.sent()).toHaveLength(before + 1));
  await within(form).findByRole("button", { name: "Send comment" });
}

/** Writes `words`, sends them, and waits to be told no reply came. */
async function sendUnanswered(
  form: HTMLElement,
  d: CommentDesk,
  words: string,
): Promise<void> {
  write(form, words);
  await send(form, d);
  await within(form).findByText(NO_REPLY);
}

function alerts(form: HTMLElement): (string | null)[] {
  return within(form)
    .queryAllByRole("alert")
    .map((a) => a.textContent);
}

/** The box is empty, nothing is said against it, and the card says saved. */
async function savedClean(form: HTMLElement): Promise<void> {
  await waitFor(() => expect(boxOf(form).value).toBe(""));
  expect(alerts(form)).toEqual([]);
  expect(screen.getByTestId("kanban-answer-status").textContent).toBe(
    "Comment saved.",
  );
}

/** Adds one file with the box's "+", waiting until it is on the list. */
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

/** Types `chars` at the box's end, one key at a time, as a person does. */
function typeInBox(box: HTMLTextAreaElement, chars: string): void {
  for (const ch of chars) {
    const next = box.value + ch;
    fireEvent.change(box, {
      target: { value: next, selectionStart: next.length },
    });
  }
}

/** Types `[[`, asks for `title`, and picks the row offered with Return. */
async function link(form: HTMLElement, title: string): Promise<void> {
  const box = boxOf(form);
  box.focus();
  typeInBox(box, "[[");
  const input = (await within(form).findByRole("combobox", {
    name: "Link to",
  })) as HTMLInputElement;
  fireEvent.change(input, { target: { value: title } });
  // Return waits on a list the typed words did not ask for, which may
  // already show this row: the list must answer these words.
  await waitFor(() => {
    const list = document.getElementById(
      input.getAttribute("aria-controls") ?? "",
    );
    expect(list).not.toBeNull();
    expect(list?.getAttribute("aria-busy")).toBeNull();
    expect(
      document.getElementById(input.getAttribute("aria-activedescendant") ?? "")
        ?.textContent,
    ).toContain(title);
  });
  fireEvent.keyDown(input, { key: "Enter" });
  await waitFor(() =>
    expect(
      [...form.querySelectorAll("[data-link-shown]")].map((m) => m.textContent),
    ).toContain(title),
  );
}

describe.each([
  ["desktop", undefined],
  ["phone", "mobile"],
] as const)("a comment sent again after no reply (%s)", (_build, mode) => {
  beforeEach(() => {
    if (mode !== undefined) vi.stubEnv("MODE", mode);
  });

  it("shows a failed re-check read without losing the original send error", async () => {
    const read = vi.fn(() => {
      throw "The re-check read failed.";
    });
    const d = commentDesk({ more: { hylla_kanban_card: read } });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    redraw(boardCard(), 1);
    await waitFor(() => expect(read).toHaveBeenCalled());
    const opener = within(form).queryByRole("button", { name: /more/i });
    if (opener !== null) fireEvent.click(opener);
    await waitFor(() =>
      expect(form.textContent).toContain("The re-check read failed."),
    );
    expect(form.textContent).toContain("Can't reach the computer");
    expect(within(form).getByText(NO_REPLY)).toBeTruthy();
    expect(boxOf(form).value).toBe(FIRST);
    expect(d.sent()).toHaveLength(1);
  });

  it("rechecks an uncertain comment by exact identity after a board read", async () => {
    const read = vi.fn(() => ({
      card: null,
      free_card: boardCard({
        comments: d.sent().map((s) => ({
          id: `hylla.work@main/comment/${s.key}`,
          author: "developer",
          body: s.text,
          to: s.to,
        })),
      }),
    }));
    const d = commentDesk({ more: { hylla_kanban_card: read } });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    redraw(boardCard(), 1);
    await waitFor(() => expect(read).toHaveBeenCalled());
    await savedClean(form);
    expect(d.sent()).toHaveLength(1);
  });

  it("does not reconcile different comment identities with the same words", async () => {
    const read = vi.fn(() => ({
      card: null,
      free_card: boardCard({
        comments: [
          { id: ELSEWHERE, author: "developer", body: FIRST, to: ["lead"] },
        ],
      }),
    }));
    const d = commentDesk({ more: { hylla_kanban_card: read } });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    redraw(boardCard(), 1);
    await waitFor(() => expect(read).toHaveBeenCalled());
    expect(boxOf(form).value).toBe(FIRST);
    expect(within(form).getByText(NO_REPLY)).toBeTruthy();
    expect(d.sent()).toHaveLength(1);
  });

  it("keeps newer words when an older uncertain comment is found saved", async () => {
    const read = vi.fn(() => ({
      card: null,
      free_card: boardCard({
        comments: d.sent().map((s) => ({
          id: `hylla.work@main/comment/${s.key}`,
          author: "developer",
          body: s.text,
          to: s.to,
        })),
      }),
    }));
    const d = commentDesk({ more: { hylla_kanban_card: read } });
    const { form, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    write(form, SECOND);
    redraw(boardCard(), 1);
    await waitFor(() => expect(read).toHaveBeenCalled());
    await waitFor(() =>
      expect(screen.getByTestId("kanban-answer-status").textContent).toBe(
        "Comment saved.",
      ),
    );
    expect(boxOf(form).value).toBe(SECOND);
    expect(d.sent()).toHaveLength(1);
  });

  // Wrong fix: a new key after every failure, which saves the same words twice.
  it("sends new words under a new key, and both are saved", async () => {
    const d = commentDesk();
    const { form } = panel(d);
    await sendUnanswered(form, d, FIRST);
    write(form, SECOND);
    await send(form, d);
    const [first, second] = d.keys();
    expect(second, "new words under the key already saved").not.toBe(first);
    expect(d.saved).toEqual([FIRST, SECOND]);
    await savedClean(form);
  });

  // Wrong fix: a new key whenever a send is tried again, which saves it twice.
  it("sends the same words under the same key, and treats the refusal as saved", async () => {
    const seen = vi.fn();
    Element.prototype.scrollIntoView = function (this: Element) {
      seen(this.getAttribute("data-entry-id"));
    };
    const d = commentDesk();
    const { form, onAnswered, redraw } = panel(d);
    await sendUnanswered(form, d, FIRST);
    await send(form, d);
    const [first, second] = d.keys();
    expect(second).toBe(first);
    expect(d.saved).toEqual([FIRST]);
    await savedClean(form);
    expect(onAnswered).toHaveBeenCalledTimes(1);
    // Brought into view by the node the desktop named, not a made-up id.
    const id = `hylla.work@main/comment/${first}`;
    const withMine = boardCard();
    withMine.comments = [{ id, author: "developer", body: FIRST }];
    redraw(withMine);
    await waitFor(() => expect(seen).toHaveBeenCalledWith(id));
  });
});

describe("the send key follows what the comment holds", () => {
  // Wrong fix: only the last words and key are kept, so a return to the first
  // words takes a new key and saves them twice.
  it("reuses the first key when the first words come back", async () => {
    const d = commentDesk({ lostReplies: 2 });
    const { form } = panel(d);
    await sendUnanswered(form, d, FIRST);
    await sendUnanswered(form, d, SECOND);
    write(form, FIRST);
    await send(form, d);
    const [first, second, third] = d.keys();
    expect(second, "new words under the key already saved").not.toBe(first);
    expect(third, "the first words under a key of their own again").toBe(first);
    expect(d.saved).toEqual([FIRST, SECOND]);
    await savedClean(form);
  });

  // Wrong fix: words compared after trimming, so a changed comment is lost.
  it("takes a new key for words that differ only in a space", async () => {
    const d = commentDesk();
    const { form } = panel(d);
    await sendUnanswered(form, d, FIRST);
    write(form, `${FIRST} `);
    await send(form, d);
    const [first, second] = d.keys();
    expect(second).not.toBe(first);
    expect(d.saved).toEqual([FIRST, `${FIRST} `]);
  });

  // Wrong fix: words compared alone, so the refusal hides that the second
  // person never got it.
  it("takes a new key when only who it goes to changes", async () => {
    const d = commentDesk();
    const { form } = panel(d, boardCard({ to: ["lead", "reviewer"] }), [
      "lead",
      "reviewer",
    ]);
    await sendUnanswered(form, d, FIRST);
    fireEvent.click(
      within(form).getByRole("button", { name: "Remove reviewer" }),
    );
    await send(form, d);
    const [first, second] = d.sent();
    expect(second.to).toEqual(["lead"]);
    expect(second.key).not.toBe(first.key);
    expect(d.saved).toEqual([FIRST, FIRST]);
    await savedClean(form);
  });

  // Wrong fix: names compared in order, so the same people saves it twice.
  it("keeps the key when the same people are picked in another order", async () => {
    const d = commentDesk();
    const { form } = panel(d, boardCard({ to: ["lead", "reviewer"] }), [
      "lead",
      "reviewer",
    ]);
    await sendUnanswered(form, d, FIRST);
    fireEvent.click(within(form).getByRole("button", { name: "Remove lead" }));
    fireEvent.keyDown(
      within(form).getByRole("button", { name: "Add recipient" }),
      { key: "Enter" },
    );
    fireEvent.click(
      within(await screen.findByRole("menu")).getByRole("menuitemcheckbox", {
        name: "lead",
      }),
    );
    fireEvent.keyDown(document.activeElement as Element, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
    await send(form, d);
    const [first, second] = d.sent();
    expect(second.to).toEqual(["reviewer", "lead"]);
    expect(second.key).toBe(first.key);
    expect(d.saved).toEqual([FIRST]);
    await savedClean(form);
  });

  // Wrong fix: words and people compared alone, so the file is refused away.
  it("takes a new key when only its files change", async () => {
    const d = commentDesk();
    const { form } = panel(d);
    await sendUnanswered(form, d, FIRST);
    await addFile(form, "shot.png");
    await send(form, d);
    const [first, second] = d.sent();
    expect(second.attachments).toEqual([`${FOLDER}/shot.png`]);
    expect(second.key).not.toBe(first.key);
    expect(d.saved).toEqual([FIRST, FIRST]);
    await savedClean(form);
  });

  it("keeps the key when the words and the file are sent again", async () => {
    const d = commentDesk();
    const { form } = panel(d);
    write(form, FIRST);
    await addFile(form, "shot.png");
    await send(form, d);
    await within(form).findByText(NO_REPLY);
    await send(form, d);
    const [first, second] = d.sent();
    expect(second.attachments).toEqual([`${FOLDER}/shot.png`]);
    expect(second.key).toBe(first.key);
    expect(d.saved).toEqual([FIRST]);
    await savedClean(form);
  });

  // A pick takes a key no link in the box holds, so a second pick always moves
  // the text; this cannot show links alone changing the key. The same-text test
  // below does. Wrong fix: the box's shown words compared rather than the text
  // sent.
  it("takes a new key when a second pick moves the text to a new link", async () => {
    let offered = TARGET;
    const candidates = (): LinkCandidates => ({
      mode: "card",
      items: [{ kind: "card", id: offered, title: "Same", column: "todo" }],
      start: 0,
      total: 1,
    });
    const d = commentDesk({
      more: {
        hylla_link_candidates: candidates,
        hylla_kanban_card: () => ({
          card: null,
          free_card: { archived: false },
        }),
      },
    });
    const { form } = panel(d);
    await link(form, "Same");
    await send(form, d);
    await within(form).findByText(NO_REPLY);
    offered = OTHER;
    write(form, "");
    await link(form, "Same");
    await send(form, d);
    const [first, second] = d.sent();
    expect(second.links?.[0]?.target).toEqual({ kind: "card", id: OTHER });
    expect(second.key).not.toBe(first.key);
    expect(d.saved).toHaveLength(2);
  });

  // The one way the text stays byte for byte and only its links change:
  // taking another device's draft. Wrong fix: links left out of the compare.
  it("takes a new key when only the links behind the same text change", async () => {
    const text = "See [Same](./ref/r1)";
    const on = { card_id: CARD };
    const pointing = (id: string): LinkRequest[] => [
      { key: "r1", target: { kind: "card", id } },
    ];
    const drafts = new DraftBoard();
    drafts.put(on, text, ["lead"], pointing(TARGET));
    const d = commentDesk({ more: drafts.answers() });
    const { form } = panel(d);
    await waitFor(() => expect(boxOf(form).value).toBe("See Same"));
    await send(form, d);
    await within(form).findByText(NO_REPLY);
    drafts.put(on, text, ["lead"], pointing(OTHER));
    write(form, "See Same, and more");
    const clash = await within(form).findByTestId("draft-clash");
    fireEvent.click(
      within(clash).getByRole("button", {
        name: "Use the other device's text",
      }),
    );
    await waitFor(() => expect(boxOf(form).value).toBe("See Same"));
    await send(form, d);
    const [first, second] = d.sent();
    expect(second.text).toBe(first.text);
    expect(second.links).toEqual(pointing(OTHER));
    expect(second.key).not.toBe(first.key);
  });
});

describe("what a saved comment leaves behind", () => {
  // Control. Wrong fix: the map outlives a send that landed, so a person who
  // means to say the same thing again is silently told it is saved.
  it("takes a new key for the same words once they landed with a reply", async () => {
    const d = commentDesk({ lostReplies: 0 });
    const { form } = panel(d);
    write(form, FIRST);
    await send(form, d);
    await savedClean(form);
    write(form, FIRST);
    await send(form, d);
    const [first, second] = d.keys();
    expect(second).not.toBe(first);
    expect(d.saved).toEqual([FIRST, FIRST]);
  });

  // The same wrong fix, reached through the refusal treated as saved.
  it("takes a new key for the same words once the refusal said they were saved", async () => {
    const d = commentDesk();
    const { form } = panel(d);
    await sendUnanswered(form, d, FIRST);
    await send(form, d);
    await savedClean(form);
    write(form, FIRST);
    await send(form, d);
    const keys = d.keys();
    expect(keys[2]).not.toBe(keys[0]);
    expect(d.saved).toEqual([FIRST, FIRST]);
    await savedClean(form);
  });

  // Wrong fix: already_saved alone believed, so a refusal naming no node reads
  // as saved under the name "undefined" and the box clears.
  it("keeps the words when a refusal says saved and names no node", async () => {
    let tries = 0;
    const d = commentDesk({
      more: {
        hylla_card_comment: () => {
          tries += 1;
          if (tries === 1) {
            throw new RemoteError("disconnected", "reply lost after commit");
          }
          throw { error: SAVED_WORDS, already_saved: true };
        },
      },
    });
    const { form, onAnswered } = panel(d);
    await sendUnanswered(form, d, FIRST);
    await send(form, d);
    expect(boxOf(form).value).toBe(FIRST);
    expect(alerts(form).join()).toContain("Comment not saved");
    expect(onAnswered).not.toHaveBeenCalled();
  });

  // Wrong fix: a landing forgets every key, so the first words, which may be
  // saved, take a new key and are saved twice.
  it("keeps other words' key when a different send lands", async () => {
    const d = commentDesk();
    const { form } = panel(d);
    await sendUnanswered(form, d, FIRST);
    write(form, SECOND);
    await send(form, d);
    await savedClean(form);
    write(form, FIRST);
    await send(form, d);
    const [first, second, third] = d.keys();
    expect(second).not.toBe(first);
    expect(third, "the first words under a key of their own again").toBe(first);
    expect(d.saved).toEqual([FIRST, SECOND]);
    await savedClean(form);
  });

  // The desktop's refusal under a key removes that key's unlinked files. A file
  // saved under the first send's key and still in the box makes it other content,
  // so it never goes under that key. Wrong fix: files left out of the compare.
  it("sends a box still holding a file under a key other than the one it was saved under", async () => {
    const d = commentDesk({ lostReplies: 2 });
    const { form } = panel(d);
    await sendUnanswered(form, d, FIRST);
    await addFile(form, "shot.png");
    await sendUnanswered(form, d, SECOND);
    write(form, FIRST);
    await send(form, d);
    const [first, second, third] = d.sent();
    expect(d.files.parts.map((p) => p.send)).toEqual([first.key]);
    expect(third.attachments).toEqual([`${FOLDER}/shot.png`]);
    expect(third.key).not.toBe(first.key);
    expect(third.key).not.toBe(second.key);
    await savedClean(form);
  });
});

describe("a refusal for words this box never sent under that key", () => {
  // Control. Wrong fix: every already_saved treated as saved, so words that
  // were never saved leave the box.
  it("keeps the words and says so, and they are never lost by sending again", async () => {
    const d = commentDesk({ heldFirst: true });
    const { form, onAnswered } = panel(d);
    write(form, FIRST);
    await send(form, d);
    const [said] = alerts(form);
    expect(said).toContain("Comment not saved");
    expect(said).toContain(SAVED_WORDS);
    expect(boxOf(form).value).toBe(FIRST);
    expect(onAnswered).not.toHaveBeenCalled();
    // Pressed again the words land, or stay in the box.
    await send(form, d);
    expect(
      d.saved.includes(FIRST) || boxOf(form).value === FIRST,
      "the words are neither on the board nor in the box",
    ).toBe(true);
  });

  // Wrong fix: a later no reply wipes what the first refusal showed, so the next
  // refusal reads as saved and clears words that were never saved.
  it("keeps the words through a refusal, a send with no reply and a refusal again", async () => {
    let tries = 0;
    const d = commentDesk({
      more: {
        hylla_card_comment: () => {
          tries += 1;
          if (tries === 2) {
            throw new RemoteError("disconnected", "reply lost after commit");
          }
          throw { error: SAVED_WORDS, already_saved: true, node_id: ELSEWHERE };
        },
      },
    });
    const { form, onAnswered } = panel(d);
    write(form, FIRST);
    await send(form, d);
    await send(form, d);
    await within(form).findByText(NO_REPLY);
    await send(form, d);
    const [first, second, third] = d.keys();
    expect(second).toBe(first);
    expect(third).toBe(first);
    expect(boxOf(form).value).toBe(FIRST);
    expect(alerts(form).join()).toContain("Comment not saved");
    expect(onAnswered).not.toHaveBeenCalled();
  });

  it("sends changed words under a new key", async () => {
    const d = commentDesk({ heldFirst: true, lostReplies: 0 });
    const { form } = panel(d);
    write(form, FIRST);
    await send(form, d);
    write(form, SECOND);
    await send(form, d);
    const [first, second] = d.keys();
    expect(second).not.toBe(first);
    expect(d.saved).toEqual([SECOND]);
    await savedClean(form);
  });
});

describe("the key files are saved under", () => {
  // Control. Wrong fix: a key minted as the person types, which saves each file
  // under a key no send uses, so it is never settled.
  it("stays the same while the person types and adds files", async () => {
    const d = commentDesk({ lostReplies: 0 });
    const { form } = panel(d);
    write(form, "Started");
    await addFile(form, "one.png");
    write(form, "Started, then went on");
    await addFile(form, "two.png");
    const sends = d.files.parts.map((p) => p.send);
    expect(sends).toHaveLength(2);
    expect(sends[1]).toBe(sends[0]);
    await send(form, d);
    expect(d.keys()).toEqual([sends[0]]);
  });

  // Wrong fix: the key files save under moves on a landing and the next send
  // takes another, so a file taken out before that send is never settled.
  it("is the next send's key after a send landed", async () => {
    const d = commentDesk({ lostReplies: 0 });
    const { form } = panel(d);
    write(form, FIRST);
    await send(form, d);
    await savedClean(form);
    write(form, SECOND);
    await addFile(form, "one.png");
    await send(form, d);
    const sends = d.files.parts.map((p) => p.send);
    expect(sends).toHaveLength(1);
    expect(d.keys()[1]).toBe(sends[0]);
    expect(d.keys()[1]).not.toBe(d.keys()[0]);
  });

  it("stays the same while the person types after a send with no reply", async () => {
    const d = commentDesk();
    const { form } = panel(d);
    await sendUnanswered(form, d, FIRST);
    await addFile(form, "one.png");
    write(form, SECOND);
    await addFile(form, "two.png");
    const sends = d.files.parts.map((p) => p.send);
    expect(sends).toHaveLength(2);
    expect(sends[1]).toBe(sends[0]);
  });
});
