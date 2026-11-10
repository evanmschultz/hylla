// @vitest-environment jsdom

/**
 * A settings change an agent asked for, on a card (DL-631 item 2): the person
 * reads every setting from and to, and answers only with Approve or Deny, a
 * denial carrying their words. The panel and Hylla's own client run for real;
 * the desktop answers through Tauri's own IPC mock. What the desktop does with
 * the decision is proven in `crates/hylla-cli/tests/serve_settings_approval.rs`.
 */

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { readFieldDraft } from "@/lib/fieldDraft";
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
import { Profiler, type ReactElement, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type Answer, desktop } from "./desktop.test-support";
import { answerDraftKey, KanbanCardDetail } from "./KanbanCardDetail";
import { openPinnedBox } from "./pinnedBox.test-support";
import {
  decidedAs,
  howLongLine,
  SettingsRequestView,
  TIMED_ASK_ENDED,
  untilWords,
} from "./SettingsRequest";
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

/** The panel as the page holds it: asked to re-read, it gets `after`. */
function ReReadPanel({
  client,
  first,
  after,
}: {
  client: HyllaClient;
  first: KanbanFreeCard;
  after: KanbanFreeCard;
}): ReactElement {
  const [card, setCard] = useState(first);
  return (
    <KanbanCardDetail
      card={card}
      person="developer"
      recipientsDefault={[]}
      client={client}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
      onStale={() => setCard(after)}
    />
  );
}

/** A desktop that refuses a late yes in `words` and reads the card it records. */
function lateYesDesk(words: string) {
  return desktop({
    hylla_card_answer: () => {
      throw `409 /card_answer: ${words}`;
    },
    hylla_kanban_card: () => ({ card: null, free_card: lateYesCard() }),
  });
}

/** A press the desktop answers only with a link that dropped. */
function linkDropped(): never {
  throw new RemoteError("disconnected", "link to the desktop closed (1006)");
}

/** What the desktop refuses a decision on an answered request with. */
function alreadyAnswered(): never {
  throw "409 /card_answer: This was already answered, so nothing more was done. The card shows the answer.";
}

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

const ENDED = "2000-01-01T00:00:00Z";
/**
 * The device reads this ask as open, so Approve is there. The desktop's clock
 * decides, and its refusal is what a test of a late yes is about.
 */
const STILL_OPEN = "2099-11-01T19:49:55Z";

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

  it("shows the desktop's length words as they come, in their largest unit", () => {
    const rust = readFileSync(
      resolve(
        __dirname,
        "../../../../crates/hylla-settings/src/board_channel_shape.rs",
      ),
      "utf8",
    );
    for (const [seconds, length] of [
      ["86_400", "1 day"],
      ["172_800", "2 days"],
      ["604_800", "7 days"],
      ["3_600", "1 hour"],
      ["7_200", "2 hours"],
      ["60", "1 minute"],
      ["90", "90 seconds"],
      ["3_599", "3599 seconds"],
    ]) {
      // The desktop's own table says the same, so the two cannot drift.
      expect(rust).toContain(`(${seconds}, "${length}")`);
      expect(
        howLongLine(
          { ...HOW, length },
          new Date("2026-11-01T19:40:00Z"),
          WHERE,
        ),
      ).toBe(
        `For ${length} from when orch asked, until 11:49 AM. Then it goes back to whole items.`,
      );
    }
  });

  it("says the time is over from its end on, and not a moment before", () => {
    const line = (now: string) => howLongLine(HOW, new Date(now), WHERE);
    expect(line("2026-11-01T19:49:54Z")).toMatch(/^For 10 minutes/);
    expect(line(END)).toBe(
      "This asked for a time that ended at 11:49 AM. It can no longer be approved. orch can ask again.",
    );
  });
});

describe("what a decision found by reading says", () => {
  it("holds the words the desktop writes, since they are matched whole", () => {
    const rust = readFileSync(
      resolve(
        __dirname,
        "../../../../crates/hylla-settings/src/board_channel_shape.rs",
      ),
      "utf8",
    );
    const written = /pub const TIMED_ASK_ENDED: &str =\s*"([^"]+)";/.exec(rust);
    expect(written?.[1]).toBe(TIMED_ASK_ENDED);
    expect(LATE_YES).toBe(TIMED_ASK_ENDED);
  });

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

  it("says the time is over, once it is", () => {
    panel(desk().client, boardCard(shapeRequest("2000-01-01T00:00:00Z")));
    const line = screen.getByTestId("kanban-settings-how-long").textContent;
    expect(line).toMatch(/^This asked for a time that ended at /);
    expect(line).toMatch(
      /It can no longer be approved\. orch can ask again\.$/,
    );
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
  });

  it("disables Approve in its place once the time is over, and leaves Deny to close it", async () => {
    const d = desk();
    panel(d.client, boardCard(shapeRequest(ENDED)));
    const form = screen.getByTestId("kanban-answer-form");
    const approve = within(form).getByRole("button", {
      name: "Approve",
    }) as HTMLButtonElement;
    expect(approve.disabled).toBe(true);
    expect(approve.getAttribute("aria-disabled")).toBeNull();
    const reason = approve.getAttribute("aria-describedby") ?? "";
    expect(document.getElementById(reason)?.textContent).toBe(
      "The time it asked for has ended.",
    );
    // Where it was: Deny keeps its own place, after it.
    const deny = within(form).getByRole("button", { name: "Deny" });
    expect(
      approve.compareDocumentPosition(deny) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    fireEvent.click(approve);
    await act(async () => {});
    expect(d.calls("hylla_card_answer")).toEqual([]);
    expect(screen.getByTestId("kanban-replying-here").textContent).toBe(
      "Deny it in the box below to close it.",
    );
    expect(form.querySelector("[data-composer-hint]")?.textContent).toBe(
      "Ctrl+Enter or ⌘+Enter presses Deny.",
    );
    fireEvent.keyDown(within(form).getByRole("textbox"), {
      key: "Enter",
      ctrlKey: true,
    });
    await waitFor(() =>
      expect(
        d
          .calls("hylla_card_answer")
          .map((c) => (c.request as { decision: string }).decision),
      ).toEqual(["deny"]),
    );
  });

  it("offers Deny alone on a lapsed question the box is not on", () => {
    const card = boardCard(shapeRequest(ENDED));
    const [ask] = card.questions;
    card.questions = [
      {
        ...ask,
        id: "hylla.work@main/question/first",
        title: "Which week?",
        body: "Which week?",
        settings_request: undefined,
      },
      ask,
    ];
    panel(desk().client, card);
    expect(screen.getByRole("button", { name: "Go to Deny" })).toBeTruthy();
    expect(
      screen.queryByRole("button", { name: "Approve or deny" }),
    ).toBeNull();
  });

  it("says a moved row and an ended time together, each truly", () => {
    panel(desk().client, boardCard(secondAskRequest("2000-01-01T00:00:00Z")));
    const shown = screen.getByTestId("kanban-settings-request");
    expect(screen.getByTestId("kanban-settings-stale").textContent).toBe(
      "A setting changed since this was asked.",
    );
    expect(
      within(screen.getByRole("list", { name: "Every change" })).getByRole(
        "listitem",
      ).textContent,
    ).toBe(
      "How board items reach orchNow: first line only, up to 50 characters.Changed since asked: now first line only, up to 50 characters",
    );
    expect(screen.getByTestId("kanban-settings-how-long").textContent).toMatch(
      /It can no longer be approved\. orch can ask again\.$/,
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
    const d = lateYesDesk(LATE_YES);
    render(
      <ReReadPanel
        client={d.client}
        first={boardCard(shapeRequest(STILL_OPEN))}
        after={lateYesCard()}
      />,
    );
    openPinnedBox();
    fireEvent.click(
      within(screen.getByTestId("kanban-answer-form")).getByRole("button", {
        name: "Approve",
      }),
    );
    const status = screen.getByTestId("kanban-answer-status");
    // The form closes with the question on the re-read, so what lasts is this.
    await waitFor(() => expect(status.textContent).toContain(LATE_YES));
    expect(status.getAttribute("role")).toBe("status");
    const detail = screen.getByTestId("kanban-card-detail").textContent;
    // The re-read has landed: the card now holds the record's words.
    expect(detail).not.toContain("asks to change settings");
    expect(detail).not.toMatch(/denied/i);
    expect(d.calls("hylla_kanban_card")).toEqual([{ cardId: CARD }]);
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByTestId("kanban-answer-form")).toBeNull();
    expect(screen.queryByTestId("kanban-answer-sent")).toBeNull();
  });

  it("says a late yes in one live region, there before the words and holding them after the re-read", async () => {
    const d = lateYesDesk(LATE_YES);
    render(
      <ReReadPanel
        client={d.client}
        first={boardCard(shapeRequest(STILL_OPEN))}
        after={lateYesCard()}
      />,
    );
    openPinnedBox();
    const status = screen.getByTestId("kanban-answer-status");
    // A live region added with its words is often not read out.
    expect(status.getAttribute("role")).toBe("status");
    expect(status.textContent).toBe("");
    fireEvent.click(
      within(screen.getByTestId("kanban-answer-form")).getByRole("button", {
        name: "Approve",
      }),
    );
    await waitFor(() => expect(status.textContent).toContain(LATE_YES));
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-answer-form")).toBeNull(),
    );
    expect(screen.getByTestId("kanban-answer-status")).toBe(status);
    expect(status.textContent).toContain(LATE_YES);
  });

  it("says a late yes a re-read brings, when the first read found nothing", async () => {
    const first = boardCard(shapeRequest(STILL_OPEN));
    const d = desktop({
      hylla_card_answer: linkDropped,
      hylla_kanban_card: () => ({ card: null, free_card: first }),
    });
    render(
      <ReReadPanel client={d.client} first={first} after={lateYesCard()} />,
    );
    openPinnedBox();
    fireEvent.click(
      within(screen.getByTestId("kanban-answer-form")).getByRole("button", {
        name: "Approve",
      }),
    );
    await waitFor(() =>
      expect(screen.getByTestId("kanban-answer-status").textContent).toContain(
        LATE_YES,
      ),
    );
    expect(screen.queryByTestId("kanban-answer-form")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
    // The box left the page with focus in it or none: the outcome takes it.
    expect(document.activeElement).toBe(
      screen.getByTestId("kanban-answer-status"),
    );
  });

  it("says a late yes the later check finds, and closes the box with the words typed", async () => {
    const first = boardCard(shapeRequest(STILL_OPEN));
    let held = first;
    const d = desktop({
      hylla_card_answer: linkDropped,
      hylla_kanban_card: () => ({ card: null, free_card: held }),
    });
    const shownAt = (reads: number) => (
      <KanbanCardDetail
        card={first}
        person="developer"
        recipientsDefault={[]}
        client={d.client}
        reads={reads}
        misses={0}
        onAnswered={vi.fn()}
        onClose={vi.fn()}
        onDeleted={vi.fn()}
        onArchived={vi.fn()}
        onMoved={vi.fn()}
        onStale={vi.fn()}
      />
    );
    const view = render(shownAt(1));
    openPinnedBox();
    const form = screen.getByTestId("kanban-answer-form");
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Typed before pressing." },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Approve" }));
    await screen.findByTestId("kanban-answer-checking");
    held = lateYesCard();
    view.rerender(shownAt(2));
    await waitFor(() =>
      expect(screen.getByTestId("kanban-answer-status").textContent).toContain(
        LATE_YES,
      ),
    );
    expect(screen.queryByTestId("kanban-answer-checking")).toBeNull();
    expect(screen.queryByTestId("kanban-answer-closed")).toBeNull();
    expect(d.calls("hylla_kanban_card")).toHaveLength(2);
  });

  it("says what the board holds when a second press finds it already answered", async () => {
    const d = desktop({
      hylla_card_answer: alreadyAnswered,
      hylla_kanban_card: () => ({ card: null, free_card: decidedCard(true) }),
    });
    render(
      <ReReadPanel
        client={d.client}
        first={boardCard()}
        after={decidedCard(true)}
      />,
    );
    openPinnedBox();
    fireEvent.click(
      within(screen.getByTestId("kanban-answer-form")).getByRole("button", {
        name: "Deny",
      }),
    );
    await waitFor(() =>
      expect(screen.getByTestId("kanban-answer-status").textContent).toContain(
        "This was already approved: 2 changes applied.",
      ),
    );
    expect(screen.queryByRole("alert")).toBeNull();
    // Nothing typed to keep: the re-read closes the question, and the box.
    await waitFor(() =>
      expect(screen.queryByTestId("kanban-answer-form")).toBeNull(),
    );
    // The decision on the card is another's, so this press sent nothing.
    expect(screen.queryByTestId("kanban-answer-sent")).toBeNull();
  });

  it("keeps the words typed for Deny when another device already approved, and says no Sent", async () => {
    const d = desktop({
      hylla_card_answer: alreadyAnswered,
      hylla_kanban_card: () => ({ card: null, free_card: decidedCard(true) }),
    });
    render(
      <ReReadPanel
        client={d.client}
        first={boardCard()}
        after={decidedCard(true)}
      />,
    );
    openPinnedBox();
    const form = screen.getByTestId("kanban-answer-form");
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Not this week." },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Deny" }));
    await waitFor(() =>
      expect(screen.getByTestId("kanban-answer-status").textContent).toContain(
        "This was already approved: 2 changes applied.",
      ),
    );
    expect(screen.queryByRole("alert")).toBeNull();
    // The re-read closes the question; the box stays with the words in it.
    await screen.findByTestId("kanban-answer-closed");
    expect(
      (
        within(screen.getByTestId("kanban-answer-form")).getByRole(
          "textbox",
        ) as HTMLTextAreaElement
      ).value,
    ).toBe("Not this week.");
    expect(readFieldDraft(answerDraftKey(CARD, Q))).toBe("Not this week.");
    expect(screen.queryByTestId("kanban-answer-sent")).toBeNull();
  });

  it("says what a re-read brings when a second press cannot read the card", async () => {
    const d = desktop({
      hylla_card_answer: alreadyAnswered,
      hylla_kanban_card: () => {
        throw "the board cannot be read";
      },
    });
    render(
      <ReReadPanel
        client={d.client}
        first={boardCard()}
        after={decidedCard(true)}
      />,
    );
    openPinnedBox();
    fireEvent.click(
      within(screen.getByTestId("kanban-answer-form")).getByRole("button", {
        name: "Approve",
      }),
    );
    await waitFor(() =>
      expect(screen.getByTestId("kanban-answer-status").textContent).toContain(
        "Approved: 2 changes applied.",
      ),
    );
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByTestId("kanban-answer-form")).toBeNull();
  });

  it("says a found decision over a status line already showing", async () => {
    const d = desktop({
      hylla_card_answer: alreadyAnswered,
      hylla_kanban_card: () => {
        throw "the board cannot be read";
      },
      hylla_card_comment: () => ({
        node_id: "hylla.work@main/comment/new",
        card_id: CARD,
        attached: 0,
      }),
    });
    render(
      <ReReadPanel
        client={d.client}
        first={boardCard()}
        after={decidedCard(true)}
      />,
    );
    openPinnedBox();
    fireEvent.click(screen.getByRole("button", { name: "Comment instead" }));
    const comment = screen.getByTestId("kanban-comment-form");
    fireEvent.change(within(comment).getByRole("textbox"), {
      target: { value: "Looking now." },
    });
    fireEvent.click(
      within(comment).getByRole("button", { name: "Send comment" }),
    );
    const status = screen.getByTestId("kanban-answer-status");
    await waitFor(() => expect(status.textContent).toBe("Comment saved."));
    fireEvent.click(screen.getByRole("button", { name: "Approve or deny" }));
    fireEvent.click(
      within(screen.getByTestId("kanban-answer-form")).getByRole("button", {
        name: "Approve",
      }),
    );
    await waitFor(() =>
      expect(status.textContent).toContain("Approved: 2 changes applied."),
    );
    expect(status.textContent).not.toContain("Comment saved.");
  });

  it("says a late yes the same when the desktop's words come as a JSON body", async () => {
    const d = lateYesDesk(JSON.stringify({ error: LATE_YES }));
    panel(d.client, boardCard(shapeRequest(STILL_OPEN)));
    const form = screen.getByTestId("kanban-answer-form");
    fireEvent.click(within(form).getByRole("button", { name: "Approve" }));
    await waitFor(() =>
      expect(screen.getByTestId("kanban-answer-status").textContent).toContain(
        LATE_YES,
      ),
    );
    expect(screen.queryByRole("alert")).toBeNull();
    // The reply shown until the next read is the one the card holds.
    expect(
      document.querySelector("[data-entry-id]")?.getAttribute("data-entry-id"),
    ).toBe(ANSWERED.answer_id);
  });

  it("says the refusal when the card cannot be read after it", async () => {
    const d = desk(() => {
      throw `409 /card_answer: ${LATE_YES}`;
    });
    panel(d.client, boardCard(shapeRequest(STILL_OPEN)));
    const form = screen.getByTestId("kanban-answer-form");
    fireEvent.click(within(form).getByRole("button", { name: "Approve" }));
    await waitFor(() =>
      expect(screen.getByTestId("kanban-answer-status").textContent).toContain(
        LATE_YES,
      ),
    );
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByTestId("kanban-answer-sent")).toBeNull();
    expect(screen.getByRole("list", { name: "Replies" }).textContent).toContain(
      LATE_YES,
    );
  });

  it("closes the box on a late yes, the words typed with it included", async () => {
    const d = lateYesDesk(LATE_YES);
    render(
      <ReReadPanel
        client={d.client}
        first={boardCard(shapeRequest(STILL_OPEN))}
        after={lateYesCard()}
      />,
    );
    openPinnedBox();
    const form = screen.getByTestId("kanban-answer-form");
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Typed before pressing." },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Approve" }));
    await waitFor(() =>
      expect(screen.getByTestId("kanban-answer-status").textContent).toContain(
        LATE_YES,
      ),
    );
    expect(screen.queryByTestId("kanban-answer-form")).toBeNull();
    expect(screen.queryByTestId("kanban-answer-closed")).toBeNull();
  });

  it("keeps a plain reply's refusal an alert, even in a late yes's words", async () => {
    const d = desk(() => {
      throw `409 /card_answer: ${LATE_YES}`;
    });
    const card = boardCard();
    delete card.questions[0].settings_request;
    panel(d.client, card);
    const form = screen.getByTestId("kanban-answer-form");
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "A plain reply." },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Send reply" }));
    const alert = await screen.findByRole("alert");
    expect(within(alert).getByText("Reply refused")).toBeTruthy();
    expect(screen.getByTestId("kanban-answer-status").textContent).toBe("");
  });

  it("says the refusal, never denied, when a late yes's link drops under it", async () => {
    const d = desktop({
      hylla_card_answer: linkDropped,
      hylla_kanban_card: () => ({ card: null, free_card: lateYesCard() }),
    });
    panel(d.client, boardCard(shapeRequest(STILL_OPEN)));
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

  it("says Sent for this press's own decision, found the same way", async () => {
    const denied = lateYesCard();
    denied.questions[0].answers[0].body = "Denied. Nothing was changed.";
    denied.questions[0].answers[0].settings_decision = {
      approved: false,
      comment: null,
      changed: 0,
    };
    const d = desktop({
      hylla_card_answer: linkDropped,
      hylla_kanban_card: () => ({ card: null, free_card: denied }),
    });
    panel(d.client, boardCard(shapeRequest(STILL_OPEN)));
    fireEvent.click(
      within(screen.getByTestId("kanban-answer-form")).getByRole("button", {
        name: "Deny",
      }),
    );
    await waitFor(() =>
      expect(screen.getByTestId("kanban-answer-sent").textContent).toBe(
        "Sent. Your decision is on the board.",
      ),
    );
  });

  it("says no Sent for a no found after a yes, which is not this press's", async () => {
    const denied = lateYesCard();
    denied.questions[0].answers[0].body = "Denied. Nothing was changed.";
    denied.questions[0].answers[0].settings_decision = {
      approved: false,
      comment: null,
      changed: 0,
    };
    const d = desktop({
      hylla_card_answer: linkDropped,
      hylla_kanban_card: () => ({ card: null, free_card: denied }),
    });
    panel(d.client, boardCard(shapeRequest(STILL_OPEN)));
    fireEvent.click(
      within(screen.getByTestId("kanban-answer-form")).getByRole("button", {
        name: "Approve",
      }),
    );
    await waitFor(() =>
      expect(screen.getByTestId("kanban-answer-status").textContent).toContain(
        "This was already denied: nothing changed.",
      ),
    );
    expect(screen.queryByTestId("kanban-answer-sent")).toBeNull();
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

const NOW = Date.parse("2026-11-01T12:00:00Z");
const MINUTE = 60_000;
const END_MS = 10 * MINUTE;
const END = new Date(NOW + END_MS).toISOString();

describe("a card left open across its end", () => {
  // The panel's own reads need real time to flow, as the deadline tests do.
  beforeEach(() => {
    vi.useFakeTimers({ now: NOW, shouldAdvanceTime: true });
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  async function pass(ms: number): Promise<void> {
    await act(async () => {
      await vi.advanceTimersByTimeAsync(ms);
    });
  }

  it("changes its words at the end with nothing pressed", async () => {
    panel(desk().client, boardCard(shapeRequest(END)));
    const shown = () =>
      screen.getByTestId("kanban-settings-request").textContent;
    expect(shown()).toContain("1 setting would change.");
    expect(shown()).toContain("Would be");
    // One polite region, there before the end, so the end is heard.
    const told = screen.getByTestId("kanban-settings-how-long");
    expect(told.getAttribute("aria-live")).toBe("polite");
    await pass(END_MS - MINUTE / 2);
    expect(shown()).toContain("1 setting would change.");
    await pass(MINUTE);
    expect(screen.getByTestId("kanban-settings-how-long")).toBe(told);
    expect(told.textContent).toContain("This asked for a time that ended at");
    for (const old of [
      "would change",
      "Nothing changes until you approve",
      "Would be",
    ])
      expect(shown()).not.toContain(old);
    expect(shown()).toContain("Now: whole items.");
  });

  it("disables Approve at the end, in its place, and leaves Deny", async () => {
    panel(desk().client, boardCard(shapeRequest(END)));
    const form = screen.getByTestId("kanban-answer-form");
    const approve = () =>
      within(form).getByRole("button", {
        name: "Approve",
      }) as HTMLButtonElement;
    expect(approve().disabled).toBe(false);
    await pass(END_MS + MINUTE);
    expect(approve().disabled).toBe(true);
    expect(within(form).getByRole("button", { name: "Deny" })).toBeTruthy();
    expect(screen.getByTestId("kanban-replying-here").textContent).toBe(
      "Deny it in the box below to close it.",
    );
  });

  it("keeps keyboard focus off Deny when the end disables Approve", async () => {
    panel(desk().client, boardCard(shapeRequest(END)));
    const form = screen.getByTestId("kanban-answer-form");
    within(form).getByRole("button", { name: "Approve" }).focus();
    await pass(END_MS + MINUTE);
    expect(document.activeElement).not.toBe(
      within(form).getByRole("button", { name: "Deny" }),
    );
    // Not left on the page either: the form holds it.
    expect(document.activeElement).toBe(form);
  });
});

describe("the one redraw at a timed ask's end", () => {
  beforeEach(() => {
    vi.useFakeTimers({ now: NOW });
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  function pass(ms: number): void {
    act(() => {
      vi.advanceTimersByTime(ms);
    });
  }

  /** The view alone, so each draw of it counts and no other timer runs. */
  function view(until: string, open = true) {
    const commits = vi.fn();
    const tree = (end: string) => (
      <Profiler id="request" onRender={commits}>
        <SettingsRequestView
          request={shapeRequest(end)}
          ofId="asked"
          open={open}
        />
      </Profiler>
    );
    const shown = render(tree(until));
    return {
      drawn: () => commits.mock.calls.length,
      moveEndTo: (end: string) => shown.rerender(tree(end)),
      unmount: shown.unmount,
    };
  }

  const WOULD = /1 setting would change\./;
  const ASKED = "Asked to change 1 setting.";

  it("draws again once at the end, and never after", () => {
    const shown = view(END);
    expect(shown.drawn()).toBe(1);
    expect(vi.getTimerCount()).toBe(1);
    pass(END_MS - 1);
    expect(screen.getByText(WOULD)).toBeTruthy();
    expect(shown.drawn()).toBe(1);
    pass(1);
    expect(screen.getByText(ASKED)).toBeTruthy();
    expect(shown.drawn()).toBe(2);
    expect(vi.getTimerCount()).toBe(0);
    pass(24 * 60 * MINUTE);
    expect(shown.drawn()).toBe(2);
  });

  it("waits for the new end when the end moves, on one timer", () => {
    const shown = view(END);
    shown.moveEndTo(new Date(NOW + 2 * END_MS).toISOString());
    expect(vi.getTimerCount()).toBe(1);
    const drawn = shown.drawn();
    pass(END_MS);
    expect(shown.drawn()).toBe(drawn);
    expect(screen.getByText(WOULD)).toBeTruthy();
    pass(END_MS);
    expect(screen.getByText(ASKED)).toBeTruthy();
    expect(shown.drawn()).toBe(drawn + 1);
  });

  it("leaves no timer once it is gone", () => {
    const shown = view(END);
    expect(vi.getTimerCount()).toBe(1);
    shown.unmount();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("waits past the longest delay a timer can hold, and draws only at the end", () => {
    const longest = 2147483647;
    const far = 40 * 24 * 60 * MINUTE;
    const delays = vi.spyOn(globalThis, "setTimeout");
    try {
      const shown = view(new Date(NOW + far).toISOString());
      const drawn = shown.drawn();
      pass(1000);
      expect(delays.mock.calls.map((call) => call[1])).toEqual([longest]);
      expect(shown.drawn()).toBe(drawn);
      pass(longest - 1000);
      expect(delays.mock.calls.map((call) => call[1])).toEqual([
        longest,
        far - longest,
      ]);
      expect(shown.drawn()).toBe(drawn);
      expect(screen.getByText(WOULD)).toBeTruthy();
      pass(far - longest);
      expect(screen.getByText(ASKED)).toBeTruthy();
      expect(shown.drawn()).toBe(drawn + 1);
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      delays.mockRestore();
    }
  });

  it("draws once when its end has already gone", () => {
    const shown = view(ENDED);
    expect(shown.drawn()).toBe(1);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("waits for nothing once decided", () => {
    view(END, false);
    expect(vi.getTimerCount()).toBe(0);
  });

  it("waits for nothing on an end it cannot read", () => {
    view("soon");
    expect(vi.getTimerCount()).toBe(0);
  });
});
