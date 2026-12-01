// @vitest-environment jsdom

/**
 * A settings change an agent asked for, on a card (DL-631 item 2): the person
 * reads every setting from and to, and answers only with Approve or Deny, a
 * denial carrying their words. The panel and Hylla's own client run for real;
 * the desktop answers through Tauri's own IPC mock. What the desktop does with
 * the decision is proven in `crates/hylla-cli/tests/it/serve_settings_approval.rs`.
 */

import {
  fieldDraftKey,
  installedDeviceDrafts,
  readFieldDraft,
  writeFieldDraft,
} from "@/lib/fieldDraft";
import {
  type MemoryRecoveryStore,
  stubDraftStorage,
} from "@/lib/fieldDraft.test-support";
import type {
  HyllaClient,
  KanbanFreeCard,
  KanbanSettingsRequest,
} from "@/lib/hylla";
import { HTTP_TIMEOUT_MS } from "@/lib/hylla/transport";
import { asidesOf } from "@/lib/setAside";
import { useWorkingFolder } from "@/lib/workingFolder";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type Answer, desktop } from "./desktop.test-support";
import { KanbanCardDetail } from "./KanbanCardDetail";
import { openPinnedBox } from "./pinnedBox.test-support";
import {
  ASKER,
  DECIDED,
  SETTINGS_CARD,
  SETTINGS_QUESTION,
  SETTINGS_REQUEST,
  settingsCard,
  staleRequest,
} from "./settingsRequest.test-support";

await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    throw `the test's desktop has no ${cmd}`;
  });
});

let recovery: MemoryRecoveryStore;
beforeEach(() => {
  recovery = stubDraftStorage().recovery;
  useWorkingFolder.getState().set("/work/hylla/app");
});
afterEach(() => {
  cleanup();
  clearMocks();
  vi.unstubAllGlobals();
  useWorkingFolder.getState().set(null);
});

const CARD = SETTINGS_CARD;
const Q = SETTINGS_QUESTION;
const REQUEST = SETTINGS_REQUEST;
const boardCard = settingsCard;
const ANSWERED = DECIDED;

function panel(c: HyllaClient, card: KanbanFreeCard = boardCard()) {
  const onAnswered = vi.fn();
  render(
    <KanbanCardDetail
      card={card}
      person="developer"
      recipientsDefault={[]}
      client={c}
      onAnswered={onAnswered}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
      onStale={vi.fn()}
    />,
  );
  // A card opens with its pinned box folded (DL-605 item 3).
  openPinnedBox();
  return onAnswered;
}

function desk(answer: Answer = () => ANSWERED) {
  return desktop({ hylla_card_answer: answer });
}

describe("a settings request on a card", () => {
  it("says why and how many, and shows every setting from and to", () => {
    panel(desk().client);
    const shown = screen.getByTestId("kanban-settings-request");
    expect(
      within(shown).getByText("Bigger files for the review week."),
    ).toBeTruthy();
    expect(within(shown).getByText(/2 settings would change\./)).toBeTruthy();
    expect(
      within(shown).getByText(/Nothing changes until you approve\./),
    ).toBeTruthy();
    const list = within(shown).getByRole("list", { name: "Every change" });
    const lines = within(list).getAllByRole("listitem");
    expect(lines).toHaveLength(2);
    // In the Settings window's own words, heard as "from … to …", the arrow
    // left out; never the raw key.
    expect(lines[0].textContent).toBe(
      "Largest attachmentSettings › Boardfrom 1 MB →  to 25 MB",
    );
    expect(lines[1].textContent).toBe(
      "Sessions listed forSettings › Boardfrom not set →  to 9 days",
    );
    expect(shown.textContent).not.toMatch(/board\.attachment_limits|value\./);
    // The words restating the changes for an agent are not drawn again.
    expect(screen.queryByText("Full question")).toBeNull();
  });

  it("folds a long list behind its count", () => {
    const many: KanbanSettingsRequest = {
      ...REQUEST,
      changes: Array.from({ length: 5 }, (_, i) => ({
        setting: `agent routes · r${i}`,
        field: "argv",
        from: "a",
        to: "b",
        words: { name: `Agent routes: r${i} · argv`, from: "a", to: "b" },
      })),
    };
    panel(desk().client, boardCard(many));
    const fold = screen.getByRole("button", { name: /every change \(5\)/i });
    expect(fold.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(fold);
    expect(
      within(screen.getByRole("list", { name: "Every change" })).getAllByRole(
        "listitem",
      ),
    ).toHaveLength(5);
  });

  it("takes no reply and no files: only Approve or Deny", () => {
    panel(desk().client);
    const form = screen.getByTestId("kanban-answer-form");
    expect(
      within(form).queryByRole("button", { name: "Send reply" }),
    ).toBeNull();
    expect(within(form).queryByTestId("add-files")).toBeNull();
    expect(within(form).getByText("Reason (optional)")).toBeTruthy();
    expect(within(form).getByRole("button", { name: "Approve" })).toBeTruthy();
    // Blank words still deny: a reason is optional.
    const deny = within(form).getByRole("button", {
      name: "Deny",
    }) as HTMLButtonElement;
    expect(deny.disabled).toBe(false);
    expect(deny.getAttribute("aria-disabled")).toBeNull();
  });

  it("draws Approve as the main action and Deny as the other", () => {
    panel(desk().client);
    const form = screen.getByTestId("kanban-answer-form");
    const approve = within(form).getByRole("button", { name: "Approve" });
    const deny = within(form).getByRole("button", { name: "Deny" });
    // As the app's own Button marks the look it drew.
    expect(approve.dataset.variant).toBe("default");
    expect(deny.dataset.variant).toBe("outline");
  });

  /**
   * A pinned area `room` px tall under lines 44 px tall, measured as a
   * browser would: jsdom measures nothing and has no ResizeObserver. The
   * returned call tells each observer the area was resized, as opening the
   * box does; restore with `vi.restoreAllMocks`.
   */
  function pinnedAreaOf(room: number): () => void {
    const told: (() => void)[] = [];
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(cb: ResizeObserverCallback) {
          told.push(() => cb([], this as unknown as ResizeObserver));
        }
        observe() {}
        disconnect() {}
      },
    );
    vi.spyOn(HTMLElement.prototype, "offsetHeight", "get").mockReturnValue(44);
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(
      function (this: HTMLElement) {
        return this.dataset.cardDock === undefined ? 0 : room;
      },
    );
    return () =>
      act(() => {
        for (const tell of told) tell();
      });
  }

  it("says Deny in full where the box is too short for Send's long words", () => {
    const opened = pinnedAreaOf(80);
    try {
      panel(desk().client);
      opened();
      const form = screen.getByTestId("kanban-answer-form");
      // The narrow case: who it goes to folded into the label line, the
      // Rendered / Raw switch beside Deny.
      expect(form.hasAttribute("data-composer-line")).toBe(true);
      const deny = within(form).getByRole("button", { name: "Deny" });
      expect(
        form.querySelector("fieldset[data-markdown-view]")?.parentElement,
      ).toBe(deny.parentElement);
      // "Send" there would hide that it refuses the change.
      expect(deny.textContent).toBe("Deny");
    } finally {
      vi.restoreAllMocks();
    }
  });

  it("approves with one press, sending the decision and nothing else", async () => {
    const d = desk();
    const onAnswered = panel(d.client);
    const form = screen.getByTestId("kanban-answer-form");
    fireEvent.click(within(form).getByRole("button", { name: "Approve" }));
    await waitFor(() =>
      expect(d.calls("hylla_card_answer")).toEqual([
        {
          request: {
            card_id: CARD,
            question_id: Q,
            text: "",
            to: [ASKER],
            decision: "approve",
          },
        },
      ]),
    );
    await waitFor(() => expect(onAnswered).toHaveBeenCalled());
    // The count the person was shown, in the card's status and the reply.
    await waitFor(() =>
      expect(screen.getByRole("status").textContent).toContain(
        "Approved: 2 changes applied.",
      ),
    );
    expect(
      screen.getByText("Approved. 2 changes applied.", {
        selector: "p, div, span",
      }),
    ).toBeTruthy();
  });

  it("while a decision is on its way, both buttons say so and stay pressable, and a second press sends nothing", async () => {
    let land: (v: unknown) => void = () => {};
    const d = desk(
      () =>
        new Promise((resolve) => {
          land = resolve;
        }),
    );
    panel(d.client);
    const form = screen.getByTestId("kanban-answer-form");
    const box = within(form).getByRole("textbox");
    box.focus();
    const approve = within(form).getByRole("button", { name: "Approve" });
    // A press keeps focus in the box, as Send's does.
    const down = new MouseEvent("mousedown", {
      bubbles: true,
      cancelable: true,
    });
    approve.dispatchEvent(down);
    expect(down.defaultPrevented).toBe(true);
    fireEvent.click(approve);
    await waitFor(() =>
      expect(approve.getAttribute("aria-disabled")).toBe("true"),
    );
    const deny = within(form).getByRole("button", { name: "Deny" });
    for (const b of [approve, deny]) {
      // Never natively disabled: a disabled button lets a press through to
      // what is under it.
      expect((b as HTMLButtonElement).disabled).toBe(false);
      expect(b.getAttribute("aria-disabled")).toBe("true");
    }
    fireEvent.click(approve);
    fireEvent.click(deny);
    expect(d.calls("hylla_card_answer")).toHaveLength(1);
    await act(async () => land(ANSWERED));
    await waitFor(() =>
      expect(screen.getByRole("status").textContent).toContain(
        "Approved: 2 changes applied.",
      ),
    );
    expect(d.calls("hylla_card_answer")).toHaveLength(1);
  });

  it("counts one change as one, in the singular", async () => {
    const one: KanbanSettingsRequest = {
      ...REQUEST,
      changes: [REQUEST.changes[0]],
    };
    const d = desk();
    panel(d.client, boardCard(one));
    const form = screen.getByTestId("kanban-answer-form");
    fireEvent.click(within(form).getByRole("button", { name: "Approve" }));
    await waitFor(() =>
      expect(screen.getByRole("status").textContent).toContain(
        "Approved: 1 change applied.",
      ),
    );
  });

  it("denies with the person's words, which go back to the agent", async () => {
    const d = desk();
    panel(d.client);
    const form = screen.getByTestId("kanban-answer-form");
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Use 20 MB instead." },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Deny" }));
    await waitFor(() =>
      expect(d.calls("hylla_card_answer")).toEqual([
        {
          request: {
            card_id: CARD,
            question_id: Q,
            text: "Use 20 MB instead.",
            to: [ASKER],
            decision: "deny",
          },
        },
      ]),
    );
    // Said once as the card's status, and the reply it sent, with the words,
    // under the question until the board holds it.
    await waitFor(() =>
      expect(screen.getByRole("status").textContent).toContain(
        "Denied: nothing changed.",
      ),
    );
    expect(
      screen.getByText(/Use 20 MB instead\./, { selector: "p, div, span" }),
    ).toBeTruthy();
  });

  it("Ctrl+Enter denies, never approves, and the line under the box says so", async () => {
    const d = desk();
    panel(d.client);
    const form = screen.getByTestId("kanban-answer-form");
    expect(form.querySelector("[data-composer-hint]")?.textContent).toBe(
      "Ctrl+Enter or ⌘+Enter presses Deny.",
    );
    const box = within(form).getByRole("textbox");
    fireEvent.keyDown(box, { key: "Enter", ctrlKey: true });
    await waitFor(() =>
      expect(
        d
          .calls("hylla_card_answer")
          .map((c) => (c.request as { decision: string }).decision),
      ).toEqual(["deny"]),
    );
  });

  it("says a setting changed since it was asked, keeps the words, and applies nothing", async () => {
    const d = desk(() => {
      throw "409 /card_answer: Sessions listed for changed after this was asked, so nothing was applied. Deny it, and the agent can ask again.";
    });
    panel(d.client);
    const form = screen.getByTestId("kanban-answer-form");
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "kept" },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Approve" }));
    const alert = await screen.findByRole("alert");
    expect(within(alert).getByText("Nothing was decided")).toBeTruthy();
    expect(alert.textContent).toContain("changed after this was asked");
    expect(
      (within(form).getByRole("textbox") as HTMLTextAreaElement).value,
    ).toBe("kept");
  });

  it("names the asker one way: Made by, asked by, its words and To", () => {
    panel(desk().client);
    const detail = screen.getByTestId("kanban-card-detail");
    expect(detail.textContent).toContain(`Made by ${ASKER}`);
    expect(detail.textContent).toContain(`asked by ${ASKER}`);
    expect(detail.textContent).toContain(`${ASKER} asks to change settings.`);
    expect(screen.getByTestId("kanban-answer-form").textContent).toContain(
      ASKER,
    );
  });

  it("says a setting changed since it was asked, before Approve, with what it holds now", () => {
    panel(desk().client, boardCard(staleRequest()));
    const note = screen.getByTestId("kanban-settings-stale");
    expect(note.textContent).toBe(
      "A setting changed since this was asked.Approve will not apply it. Deny it, and the agent can ask again.",
    );
    const lines = within(
      screen.getByRole("list", { name: "Every change" }),
    ).getAllByRole("listitem");
    expect(lines[1].textContent).toBe(
      "Sessions listed forSettings › Boardfrom 30 days →  to 9 daysChanged since asked: now 30 days",
    );
    // The first did not change, so it says nothing more.
    expect(lines[0].querySelector("[data-setting-changed]")).toBeNull();
    const approve = within(screen.getByTestId("kanban-answer-form")).getByRole(
      "button",
      { name: "Approve" },
    );
    expect(
      note.compareDocumentPosition(approve) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  });

  it("says nothing changed once the request is decided", () => {
    const card = boardCard(staleRequest());
    card.questions[0].answers = [
      {
        id: ANSWERED.answer_id,
        author: "developer",
        body: "Denied. Nothing was changed.",
        settings_decision: { approved: false, comment: null, changed: 0 },
      },
    ];
    panel(desk().client, card);
    expect(screen.queryByTestId("kanban-settings-stale")).toBeNull();
    expect(screen.queryByText(/Changed since asked/)).toBeNull();
  });

  it("shows the decision as the board holds it once answered", () => {
    const card = boardCard();
    card.questions[0].answers = [
      {
        id: ANSWERED.answer_id,
        author: "developer",
        body: "Denied. Nothing was changed.\n\nUse 20 MB instead.",
        settings_decision: {
          approved: false,
          comment: "Use 20 MB instead.",
          changed: 0,
        },
      },
    ];
    panel(desk().client, card);
    expect(screen.queryByTestId("kanban-settings-approve")).toBeNull();
    expect(
      screen.queryByText(/Nothing changes until you approve\./),
    ).toBeNull();
    // Decided, it no longer says what would happen.
    expect(screen.queryByText(/would change/)).toBeNull();
    expect(screen.getByText("Asked to change 2 settings.")).toBeTruthy();
  });

  describe("when the desktop does not respond in time", () => {
    // The client's own deadline runs on these timers; real time still flows.
    beforeEach(() => {
      vi.useFakeTimers({ shouldAdvanceTime: true });
    });
    afterEach(() => {
      vi.useRealTimers();
    });

    /** The card as the desktop reads it once `settings.db` holds `approved`. */
    function decidedCard(approved: boolean): KanbanFreeCard {
      const card = boardCard();
      card.column = "done";
      card.body = approved
        ? "Approved: 2 changes applied."
        : "Denied: nothing changed.";
      card.questions[0].answers = [
        {
          id: ANSWERED.answer_id,
          author: "developer",
          body: approved
            ? "Approved. 2 changes applied."
            : "Denied. Nothing was changed.",
          to: [ASKER],
          settings_decision: { approved, comment: null, changed: 0 },
        },
      ];
      return card;
    }

    /** Presses `button`, then waits out the client's deadline. */
    async function pressUnanswered(button: string, reads: () => unknown) {
      const d = desktop({
        hylla_card_answer: () => new Promise(() => {}),
        hylla_kanban_card: reads,
      });
      const onAnswered = panel(d.client);
      fireEvent.click(
        within(screen.getByTestId("kanban-answer-form")).getByRole("button", {
          name: button,
        }),
      );
      await act(async () => {
        await vi.advanceTimersByTimeAsync(HTTP_TIMEOUT_MS);
      });
      return { d, onAnswered };
    }

    it("reads the card and says the decision it holds, never that nothing is known", async () => {
      const { d, onAnswered } = await pressUnanswered("Approve", () => ({
        card: null,
        free_card: decidedCard(true),
      }));
      await waitFor(() =>
        expect(screen.getByRole("status").textContent).toContain(
          "Approved: 2 changes applied.",
        ),
      );
      expect(screen.queryByRole("alert")).toBeNull();
      expect(d.calls("hylla_kanban_card")).toEqual([{ cardId: CARD }]);
      expect(onAnswered).toHaveBeenCalled();
    });

    it("says it was decided otherwise when the card holds another decision", async () => {
      await pressUnanswered("Approve", () => ({
        card: null,
        free_card: decidedCard(false),
      }));
      await waitFor(() =>
        expect(screen.getByRole("status").textContent).toContain(
          "This was already denied: nothing changed.",
        ),
      );
      expect(screen.queryByRole("alert")).toBeNull();
    });

    describe("the card holds a decision with other words than the box's", () => {
      const MINE = "Use 20 MB instead.";
      const isAside = (key: string) => key.startsWith("aside/");
      const asides = () =>
        asidesOf(installedDeviceDrafts(), CARD)?.map((a) => a.text);
      const replyBox = () =>
        within(screen.getByTestId("kanban-answer-form")).getByRole(
          "textbox",
        ) as HTMLTextAreaElement;

      /** Denies with `MINE` typed; the card then holds `comment` as the decision's words. */
      async function denied(comment: string | null) {
        const d = desktop({
          hylla_card_answer: () => new Promise(() => {}),
          hylla_kanban_card: () => {
            const card = decidedCard(false);
            const answer = card.questions[0].answers[0];
            answer.settings_decision = { approved: false, comment, changed: 0 };
            return { card: null, free_card: card };
          },
        });
        const onAnswered = panel(d.client);
        fireEvent.change(replyBox(), { target: { value: MINE } });
        fireEvent.click(
          within(screen.getByTestId("kanban-answer-form")).getByRole("button", {
            name: "Deny",
          }),
        );
        await act(async () => {
          await vi.advanceTimersByTimeAsync(HTTP_TIMEOUT_MS);
        });
        return { onAnswered };
      }

      it("sets the box's words aside on disk, then clears the box", async () => {
        const { onAnswered } = await denied("Raise it to 50 MB.");
        await waitFor(() => expect(onAnswered).toHaveBeenCalled());
        expect(asides()).toEqual([MINE]);
        expect(recovery.records.get(asideKey())?.body.text).toBe(MINE);
        expect(readFieldDraft(fieldDraftKey("board-answer", CARD, Q))).toBe("");
      });

      it("clears the box with nothing set aside when the words are the same", async () => {
        const { onAnswered } = await denied(MINE);
        await waitFor(() => expect(onAnswered).toHaveBeenCalled());
        expect(asides()).toEqual([]);
        expect(readFieldDraft(fieldDraftKey("board-answer", CARD, Q))).toBe("");
      });

      it("keeps the box's words until the aside is on disk, and clears nothing when it fails", async () => {
        recovery.holdIf = isAside;
        const { onAnswered } = await denied("Raise it to 50 MB.");
        await waitFor(() => expect(recovery.heldCount).toBe(1));
        expect(readFieldDraft(fieldDraftKey("board-answer", CARD, Q))).toBe(
          MINE,
        );
        expect(onAnswered).not.toHaveBeenCalled();
        await act(async () =>
          recovery.answerHeld(new Error("the disk is full")),
        );
        await act(async () => {
          await vi.advanceTimersByTimeAsync(100);
        });
        expect(onAnswered).not.toHaveBeenCalled();
        expect(replyBox().value).toBe(MINE);
        expect(readFieldDraft(fieldDraftKey("board-answer", CARD, Q))).toBe(
          MINE,
        );
      });

      it("typed while the aside's write waits: keeps the new words in the box", async () => {
        recovery.holdIf = isAside;
        const { onAnswered } = await denied("Raise it to 50 MB.");
        await waitFor(() => expect(recovery.heldCount).toBe(1));
        // The box is read-only while it sends, so the new words reach it
        // through its kept copy, as another field of the same box writes it.
        const LATER = "Use 30 MB instead.";
        act(() =>
          writeFieldDraft(fieldDraftKey("board-answer", CARD, Q), LATER),
        );
        expect(replyBox().value).toBe(LATER);
        await act(async () => recovery.answerHeld());
        await act(async () => {
          await vi.advanceTimersByTimeAsync(100);
        });
        expect(replyBox().value).toBe(LATER);
        expect(readFieldDraft(fieldDraftKey("board-answer", CARD, Q))).toBe(
          LATER,
        );
        expect(asides()).toEqual([MINE]);
        expect(recovery.records.get(asideKey())?.body.text).toBe(MINE);
        expect(onAnswered).not.toHaveBeenCalled();
      });

      /** The one aside's key. */
      function asideKey(): string {
        return asidesOf(installedDeviceDrafts(), CARD)?.[0]?.key ?? "";
      }
    });

    it("says no decision is shown yet when the card holds none, and keeps the words", async () => {
      await pressUnanswered("Deny", () => ({
        card: null,
        free_card: boardCard(),
      }));
      // The board read the panel asked for has not landed; one that still
      // shows no decision says only what is known.
      expect(screen.queryByText(/Approved:|Denied:/)).toBeNull();
      expect(
        screen.getByTestId("kanban-answer-checking").textContent,
      ).toContain("Checking");
    });
  });

  it("names each setting by the desktop's words, the place left out where it has none", () => {
    const one: KanbanSettingsRequest = {
      ...REQUEST,
      changes: [
        {
          setting: "settings · enrichment.claim_policy",
          field: "value.lease_ms",
          from: "1",
          to: "2",
          words: {
            name: "Enrichment claim policy · lease ms",
            place: null,
            from: "1",
            to: "2",
          },
        },
      ],
    };
    panel(desk().client, boardCard(one));
    const line = within(
      screen.getByRole("list", { name: "Every change" }),
    ).getByRole("listitem");
    expect(line.textContent).toBe(
      "Enrichment claim policy · lease msfrom 1 →  to 2",
    );
    expect(line.querySelector("[data-setting-where]")).toBeNull();
  });
});
