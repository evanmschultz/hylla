// @vitest-environment jsdom

/**
 * A settings change an agent asked for, on a card (DL-631 item 2): the person
 * reads every setting from and to, and answers only with Approve or Deny, a
 * denial carrying their words. The panel and Hylla's own client run for real;
 * the desktop answers through Tauri's own IPC mock. What the desktop does with
 * the decision is proven in `crates/hylla-cli/tests/serve_settings_approval.rs`.
 */

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import type {
  HyllaClient,
  KanbanFreeCard,
  KanbanSettingsRequest,
} from "@/lib/hylla";
import { HTTP_TIMEOUT_MS } from "@/lib/hylla/transport";
import { RemoteError } from "@/lib/remote/rpcClient";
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
import { decidedAs, howLongLine, untilWords } from "./SettingsRequest";
import {
  ASKER,
  DECIDED,
  LATE_YES,
  lateYesCard,
  SETTINGS_CARD,
  SETTINGS_QUESTION,
  SETTINGS_REQUEST,
  secondAskRequest,
  settingsCard,
  shapeRequest,
  staleRequest,
} from "./settingsRequest.test-support";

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

describe("how long a timed ask holds", () => {
  const WHERE = { locale: "en-US", timeZone: "America/Los_Angeles" };
  const END = "2026-11-01T19:49:55Z";
  const HOW = {
    session: "orch",
    length: "10 minutes",
    until: END,
    returns_to: "whole items",
  };

  it("says the end in the reader's own time", () => {
    expect(untilWords(END, new Date("2026-11-01T19:40:00Z"), WHERE)).toBe(
      "11:49 AM",
    );
    expect(
      untilWords(END, new Date("2026-11-01T19:40:00Z"), {
        locale: "en-US",
        timeZone: "Asia/Tokyo",
      }),
    ).toBe("4:49 AM");
  });

  it("names the day when the end is not today", () => {
    expect(untilWords(END, new Date("2026-10-31T19:40:00Z"), WHERE)).toBe(
      "Sun, Nov 1, 11:49 AM",
    );
  });

  it("shows an end it cannot read as it came", () => {
    expect(untilWords("soon", new Date(), WHERE)).toBe("soon");
  });

  it("reads as one plain line", () => {
    expect(howLongLine(HOW, new Date("2026-11-01T19:40:00Z"), WHERE)).toBe(
      "For 10 minutes from when orch asked, until 11:49 AM. Then it goes back to whole items.",
    );
  });

  it("says the time is over from its end on, and not a moment before", () => {
    const line = (now: string) => howLongLine(HOW, new Date(now), WHERE);
    expect(line("2026-11-01T19:49:54Z")).toMatch(/^For 10 minutes/);
    expect(line(END)).toBe(
      "This asked for a time that ended at 11:49 AM. Approve will change nothing. orch can ask again.",
    );
  });
});

describe("what a decision found by reading says", () => {
  it("says a late yes in the refusal's words, whichever button was pressed", () => {
    expect(decidedAs("approve", false, 1, LATE_YES)).toBe(LATE_YES);
    expect(decidedAs("deny", false, 1, LATE_YES)).toBe(LATE_YES);
  });

  it("keeps a real no as a no, the same words typed as its reason included", () => {
    expect(decidedAs("approve", false, 1, "Denied. Nothing was changed.")).toBe(
      "This was already denied: nothing changed.",
    );
    // A denial's body starts with its own line, whatever the person typed.
    expect(
      decidedAs(
        "approve",
        false,
        1,
        `Denied. Nothing was changed: Largest attachment.\n\n${LATE_YES}`,
      ),
    ).toBe("This was already denied: nothing changed.");
  });
});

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

  it("says a channel shape as one setting, in one sentence, and how long", async () => {
    const d = desk();
    panel(d.client, boardCard(shapeRequest("2099-11-01T19:49:55Z")));
    const shown = screen.getByTestId("kanban-settings-request");
    expect(within(shown).getByText(/1 setting would change\./)).toBeTruthy();
    const lines = within(
      within(shown).getByRole("list", { name: "Every change" }),
    ).getAllByRole("listitem");
    expect(lines).toHaveLength(1);
    expect(lines[0].textContent).toBe(
      "How board items reach orchNow: whole items. Would be: first line only, up to 200 characters.",
    );
    const line = screen.getByTestId("kanban-settings-how-long").textContent;
    expect(line).toMatch(/^For 10 minutes from when orch asked, until /);
    expect(line).toMatch(/\. Then it goes back to whole items\.$/);
    for (const hard of [
      "stated time",
      "not set",
      "UTC",
      "3 settings",
      "value.",
    ])
      expect(shown.textContent).not.toContain(hard);
    const form = screen.getByTestId("kanban-answer-form");
    fireEvent.click(within(form).getByRole("button", { name: "Approve" }));
    await waitFor(() =>
      expect(screen.getByRole("status").textContent).toContain(
        "Approved: 1 change applied.",
      ),
    );
  });

  it("says the time is over before Approve, once it is", () => {
    panel(desk().client, boardCard(shapeRequest("2000-01-01T00:00:00Z")));
    const line = screen.getByTestId("kanban-settings-how-long").textContent;
    expect(line).toMatch(/^This asked for a time that ended at /);
    expect(line).toMatch(/Approve will change nothing\. orch can ask again\.$/);
    expect(line).not.toContain("Then it goes back");
    // The whole card: nothing else on it says a change would happen.
    const card = screen.getByTestId("kanban-card-detail").textContent;
    for (const old of [
      "would change",
      "Nothing changes until you approve",
      "Would be",
    ])
      expect(card).not.toContain(old);
    const shown = screen.getByTestId("kanban-settings-request");
    expect(within(shown).getByText("Asked to change 1 setting.")).toBeTruthy();
    expect(
      within(
        within(shown).getByRole("list", { name: "Every change" }),
      ).getByRole("listitem").textContent,
    ).toBe("How board items reach orchNow: whole items.");
    // Approve stays, so the person hears the desktop's refusal.
    expect(
      within(screen.getByTestId("kanban-answer-form")).getByRole("button", {
        name: "Approve",
      }),
    ).toBeTruthy();
  });

  it("says a moved row and an ended time together, each truly", () => {
    panel(desk().client, boardCard(secondAskRequest("2000-01-01T00:00:00Z")));
    const shown = screen.getByTestId("kanban-settings-request");
    expect(screen.getByTestId("kanban-settings-stale").textContent).toBe(
      "A setting changed since this was asked.Approve will not apply it. Deny it, and the agent can ask again.",
    );
    expect(
      within(screen.getByRole("list", { name: "Every change" })).getByRole(
        "listitem",
      ).textContent,
    ).toBe(
      "How board items reach orchNow: first line only, up to 50 characters.Changed since asked: now first line only, up to 50 characters",
    );
    expect(screen.getByTestId("kanban-settings-how-long").textContent).toMatch(
      /Approve will change nothing\. orch can ask again\.$/,
    );
    expect(within(shown).getByText("Asked to change 1 setting.")).toBeTruthy();
    for (const old of ["would change", "Would be"])
      expect(shown.textContent).not.toContain(old);
  });

  // The question closes on the reply sent from here, while the request it holds
  // is still the live read, until the next read brings the record.
  it.each([
    [
      "Deny",
      "after the end",
      "2000-01-01T00:00:00Z",
      "Denied: nothing changed.",
    ],
    [
      "Deny",
      "before the end",
      "2099-11-01T19:49:55Z",
      "Denied: nothing changed.",
    ],
    [
      "Approve",
      "before the end",
      "2099-11-01T19:49:55Z",
      "Approved: 1 change applied.",
    ],
  ])("says what was asked, never what would be, once %s %s has gone", async (button, _when, until, said) => {
    panel(desk().client, boardCard(shapeRequest(until)));
    const form = screen.getByTestId("kanban-answer-form");
    fireEvent.click(within(form).getByRole("button", { name: button }));
    await waitFor(() =>
      expect(screen.getByRole("status").textContent).toContain(said),
    );
    expect(
      within(screen.getByRole("list", { name: "Every change" })).getByRole(
        "listitem",
      ).textContent,
    ).toBe(
      "How board items reach orchAsked for: first line only, up to 200 characters.",
    );
    const shown = screen.getByTestId("kanban-settings-request").textContent;
    for (const old of ["Would be", "Now:", "would change"])
      expect(shown).not.toContain(old);
  });

  it("reads a second ask by the first shape, once the first landed", () => {
    panel(desk().client, boardCard(secondAskRequest("2099-11-01T19:49:55Z")));
    const note = screen.getByTestId("kanban-settings-stale");
    expect(note.textContent).toBe(
      "A setting changed since this was asked.Approve will not apply it. Deny it, and the agent can ask again.",
    );
    const line = within(
      screen.getByRole("list", { name: "Every change" }),
    ).getByRole("listitem");
    expect(line.textContent).toBe(
      "How board items reach orchNow: first line only, up to 50 characters. Would be: first line only, up to 200 characters.Changed since asked: now first line only, up to 50 characters",
    );
    expect(screen.getByTestId("kanban-settings-how-long").textContent).toMatch(
      /\. Then it goes back to whole items\.$/,
    );
    const shown = screen.getByTestId("kanban-settings-request");
    expect(within(shown).getByText(/1 setting would change\./)).toBeTruthy();
  });

  it("says nothing of how long once the request is decided", () => {
    const card = boardCard(shapeRequest("2099-11-01T19:49:55Z"));
    card.questions[0].answers = [
      {
        id: ANSWERED.answer_id,
        author: "developer",
        body: "Approved. 1 change applied.",
        settings_decision: { approved: true, comment: null, changed: 1 },
      },
    ];
    panel(desk().client, card);
    expect(screen.queryByTestId("kanban-settings-how-long")).toBeNull();
  });

  it("says the desktop's refusal of a late yes in its plain words", async () => {
    const d = desk(() => {
      throw "409 /card_answer: This asked for a time that has ended, so nothing changed. Ask again.";
    });
    panel(d.client, boardCard(shapeRequest("2000-01-01T00:00:00Z")));
    const form = screen.getByTestId("kanban-answer-form");
    fireEvent.click(within(form).getByRole("button", { name: "Approve" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain(
      "This asked for a time that has ended, so nothing changed. Ask again.",
    );
    expect(alert.textContent).not.toContain("Approved");
    // The refusal is recorded as the decision, so the title never says none was.
    expect(within(alert).getByText("The time had ended")).toBeTruthy();
    expect(within(alert).queryByText("Nothing was decided")).toBeNull();
  });

  it("titles a late yes the same when the desktop's words come as a JSON body", async () => {
    const d = desk(() => {
      throw `409 /card_answer: ${JSON.stringify({ error: LATE_YES })}`;
    });
    panel(d.client, boardCard(shapeRequest("2000-01-01T00:00:00Z")));
    const form = screen.getByTestId("kanban-answer-form");
    fireEvent.click(within(form).getByRole("button", { name: "Approve" }));
    const alert = await screen.findByRole("alert");
    expect(within(alert).getByText("The time had ended")).toBeTruthy();
    expect(within(alert).getByText(LATE_YES)).toBeTruthy();
  });

  it("says the refusal, never denied, when a late yes's link drops under it", async () => {
    const d = desktop({
      hylla_card_answer: () => {
        throw new RemoteError(
          "disconnected",
          "link to the desktop closed (1006)",
        );
      },
      hylla_kanban_card: () => ({ card: null, free_card: lateYesCard() }),
    });
    panel(d.client, boardCard(shapeRequest("2000-01-01T00:00:00Z")));
    fireEvent.click(
      within(screen.getByTestId("kanban-answer-form")).getByRole("button", {
        name: "Approve",
      }),
    );
    await waitFor(() =>
      expect(screen.getByRole("status").textContent).toContain(LATE_YES),
    );
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByTestId("kanban-card-detail").textContent).not.toMatch(
      /denied/i,
    );
    expect(screen.queryByTestId("kanban-answer-sent")).toBeNull();
  });

  it("says Sent for a decision that stands, found the same way", async () => {
    const denied = lateYesCard();
    denied.questions[0].answers[0].body = "Denied. Nothing was changed.";
    const d = desktop({
      hylla_card_answer: () => {
        throw new RemoteError(
          "disconnected",
          "link to the desktop closed (1006)",
        );
      },
      hylla_kanban_card: () => ({ card: null, free_card: denied }),
    });
    panel(d.client, boardCard(shapeRequest("2000-01-01T00:00:00Z")));
    fireEvent.click(
      within(screen.getByTestId("kanban-answer-form")).getByRole("button", {
        name: "Approve",
      }),
    );
    await waitFor(() =>
      expect(screen.getByTestId("kanban-answer-sent").textContent).toBe(
        "Sent. Your decision is on the board.",
      ),
    );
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

    it("says the refusal, never denied, when a late yes's reply is lost", async () => {
      await pressUnanswered("Approve", () => ({
        card: null,
        free_card: lateYesCard(),
      }));
      await waitFor(() =>
        expect(screen.getByRole("status").textContent).toContain(LATE_YES),
      );
      expect(screen.queryByRole("alert")).toBeNull();
      expect(screen.getByTestId("kanban-card-detail").textContent).not.toMatch(
        /denied/i,
      );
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
