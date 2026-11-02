// @vitest-environment jsdom

/**
 * Approve and Deny on a settings request, from the phone (DL-631 item 2): the
 * card's own panel, on the phone's module graph, where every desktop command
 * goes through the phone's IPC router (`ipc/core.ts`, `ipc/routes.ts`) and its
 * real rpc client to the desktop's `/rpc`. The socket under that client is
 * the boundary; the desktop's side of `hylla_card_answer` over `/rpc` is
 * proven in `app/src-tauri/src/modules/remote/rpc/cmd_hylla.rs`.
 */

import { DraftBoard } from "@/features/kanban/boardDraft.test-support";
import { KanbanCardDetail } from "@/features/kanban/KanbanCardDetail";
import { openPinnedBox } from "@/features/kanban/pinnedBox.test-support";
import {
  ASKER,
  DECIDED,
  LATE_YES,
  lateYesCard,
  SETTINGS_CARD,
  SETTINGS_QUESTION,
  settingsCard,
  shapeRequest,
  staleRequest,
} from "@/features/kanban/settingsRequest.test-support";
import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import { createHyllaClient } from "@/lib/hylla";
import { HTTP_TIMEOUT_MS } from "@/lib/hylla/transport";
import {
  type DesktopSocket,
  desktopSocket,
} from "@/lib/remote/desktopSocket.test-support";
import { SHIPPED_MAX_FRAME } from "@/lib/remote/frameBound.test-support";
import { createRpcClient } from "@/lib/remote/rpcClient";
import type { PhoneFrame } from "@/lib/remote/rpcFrames";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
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
import { installRpcLink } from "./ipc/link";
import { forgetDesktopListeners, setRemoteInvoker } from "./ipc/routes";

/** What a command answers when the desktop took the call and its reply is lost. */
const NO_REPLY = Symbol("no reply");

/**
 * The desktop behind the phone's link: each call is answered by its command,
 * as `/rpc` answers it, and one it has no answer for is refused in the
 * desktop's words.
 */
function linkedDesktop(
  answers: Record<string, (call: PhoneFrame) => unknown>,
): {
  desk: DesktopSocket;
  asked: (cmd: string) => unknown[];
} {
  const desk = desktopSocket();
  const send = desk.socket.send;
  // The reply box's draft, kept as the desktop keeps it.
  const drafts = new DraftBoard().answers();
  desk.socket.send = (data) => {
    send(data);
    const call = desk.sent[desk.sent.length - 1];
    queueMicrotask(() => {
      const draft = drafts[call.cmd];
      const answer =
        answers[call.cmd] ??
        (draft === undefined
          ? undefined
          : (c: PhoneFrame) =>
              draft(
                c.kind === "CALL" ? (c.args as Record<string, unknown>) : {},
              ));
      if (answer === undefined) {
        desk.deliver({
          kind: "ERR",
          id: call.id,
          message: `"${call.cmd}" is not declared in Settings > Pairing > What the phone may start`,
        });
        return;
      }
      try {
        const value = answer(call);
        if (value === NO_REPLY) return;
        desk.deliver({ kind: "OK_JSON", id: call.id, value });
      } catch (e) {
        desk.deliver({ kind: "ERR", id: call.id, message: String(e) });
      }
    });
  };
  installRpcLink(createRpcClient(desk.socket, { maxFrame: SHIPPED_MAX_FRAME }));
  return {
    desk,
    asked: (cmd) =>
      desk.sent.flatMap((f) =>
        f.cmd === cmd && f.kind === "CALL" ? [f.args] : [],
      ),
  };
}

beforeEach(() => {
  vi.stubEnv("MODE", "mobile");
  stubDraftStorage();
  mockWindows("main");
  // The phone shell's own commands; none is the subject here.
  mockIPC(() => null);
});

afterEach(() => {
  cleanup();
  setRemoteInvoker(null);
  forgetDesktopListeners();
  clearMocks();
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
});

function panel(card = settingsCard()) {
  render(
    <KanbanCardDetail
      card={card}
      person="developer"
      recipientsDefault={[]}
      client={createHyllaClient({ transport: { kind: "tauri" } })}
      onAnswered={vi.fn()}
      onClose={vi.fn()}
      onDeleted={vi.fn()}
      onArchived={vi.fn()}
      onMoved={vi.fn()}
      onStale={vi.fn()}
    />,
  );
  openPinnedBox();
  return screen.getByTestId("kanban-answer-form");
}

describe("a settings request answered from the phone", () => {
  it("shows every change and sends Approve to the desktop over the link", async () => {
    const { asked } = linkedDesktop({ hylla_card_answer: () => DECIDED });
    const form = panel();
    const list = screen.getByRole("list", { name: "Every change" });
    const lines = within(list).getAllByRole("listitem");
    expect(lines).toHaveLength(2);
    // The phone names each setting in the desktop's words too.
    expect(lines[0].textContent).toContain("Largest attachment");
    expect(list.textContent).not.toMatch(/board\.|value\./);

    fireEvent.click(within(form).getByRole("button", { name: "Approve" }));
    await waitFor(() =>
      expect(asked("hylla_card_answer")).toEqual([
        {
          request: {
            card_id: SETTINGS_CARD,
            question_id: SETTINGS_QUESTION,
            text: "",
            to: [ASKER],
            decision: "approve",
          },
        },
      ]),
    );
    await waitFor(() =>
      expect(screen.getByRole("status").textContent).toContain(
        "Approved: 2 changes applied.",
      ),
    );
  });

  it("sends Deny with the person's words", async () => {
    const { asked } = linkedDesktop({ hylla_card_answer: () => DECIDED });
    const form = panel();
    fireEvent.change(within(form).getByRole("textbox"), {
      target: { value: "Not this week." },
    });
    fireEvent.click(within(form).getByRole("button", { name: "Deny" }));
    await waitFor(() =>
      expect(asked("hylla_card_answer")).toEqual([
        {
          request: {
            card_id: SETTINGS_CARD,
            question_id: SETTINGS_QUESTION,
            text: "Not this week.",
            to: [ASKER],
            decision: "deny",
          },
        },
      ]),
    );
  });

  it("names the asker one way: Made by, asked by, its words and To", () => {
    linkedDesktop({});
    const form = panel();
    const detail = screen.getByTestId("kanban-card-detail");
    expect(detail.textContent).toContain(`Made by ${ASKER}`);
    expect(detail.textContent).toContain(`asked by ${ASKER}`);
    expect(detail.textContent).toContain(`${ASKER} asks to change settings.`);
    expect(form.textContent).toContain(ASKER);
  });

  it("says a setting changed since it was asked, before Approve", () => {
    linkedDesktop({});
    const form = panel(settingsCard(staleRequest()));
    const note = screen.getByTestId("kanban-settings-stale");
    expect(note.textContent).toContain(
      "A setting changed since this was asked.",
    );
    expect(screen.getByText("Changed since asked: now 30 days")).toBeTruthy();
    // Read before the buttons.
    const approve = within(form).getByRole("button", { name: "Approve" });
    expect(
      note.compareDocumentPosition(approve) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  });

  it("says a channel shape in one sentence and how long, in the phone's own time", () => {
    linkedDesktop({});
    panel(settingsCard(shapeRequest("2099-11-01T19:49:55Z")));
    const line = screen.getByTestId("kanban-settings-how-long").textContent;
    expect(line).toMatch(/^For 10 minutes from when orch asked, until /);
    expect(line).toMatch(/\. Then it goes back to whole items\.$/);
    expect(line).not.toContain("UTC");
    expect(
      screen.getByText(
        "Now: whole items. Would be: first line only, up to 200 characters.",
      ),
    ).toBeTruthy();
  });

  it("says no change would happen once the time is over", () => {
    linkedDesktop({});
    panel(settingsCard(shapeRequest("2000-01-01T00:00:00Z")));
    const shown = screen.getByTestId("kanban-settings-request").textContent;
    for (const old of [
      "would change",
      "Nothing changes until you approve",
      "Would be",
    ])
      expect(shown).not.toContain(old);
    expect(shown).toContain("Now: whole items.");
    expect(shown).toContain("Approve will change nothing.");
  });

  it("says the desktop's refusal of a late yes in its plain words", async () => {
    linkedDesktop({
      hylla_card_answer: () => {
        throw "This asked for a time that has ended, so nothing changed. Ask again.";
      },
    });
    const form = panel(settingsCard(shapeRequest("2000-01-01T00:00:00Z")));
    fireEvent.click(within(form).getByRole("button", { name: "Approve" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain(
      "This asked for a time that has ended, so nothing changed. Ask again.",
    );
    expect(within(alert).getByText("The time had ended")).toBeTruthy();
    expect(within(alert).queryByText("Nothing was decided")).toBeNull();
  });

  describe("when the desktop's reply is lost", () => {
    // The client's own deadline runs on these timers; real time still flows.
    beforeEach(() => {
      vi.useFakeTimers({ shouldAdvanceTime: true });
    });
    afterEach(() => {
      vi.useRealTimers();
    });

    it("says the refusal of a late yes, never denied", async () => {
      linkedDesktop({
        hylla_card_answer: () => NO_REPLY,
        hylla_kanban_card: () => ({ card: null, free_card: lateYesCard() }),
      });
      const form = panel(settingsCard(shapeRequest("2000-01-01T00:00:00Z")));
      fireEvent.click(within(form).getByRole("button", { name: "Approve" }));
      await act(async () => {
        await vi.advanceTimersByTimeAsync(HTTP_TIMEOUT_MS);
      });
      await waitFor(() =>
        expect(screen.getByRole("status").textContent).toContain(LATE_YES),
      );
      expect(screen.queryByRole("alert")).toBeNull();
      expect(screen.getByTestId("kanban-card-detail").textContent).not.toMatch(
        /denied/i,
      );
    });
  });

  it("says the desktop's refusal and keeps the words", async () => {
    linkedDesktop({
      hylla_card_answer: () => {
        throw "Sessions listed for changed after this was asked, so nothing was applied. Deny it, and the agent can ask again.";
      },
    });
    const form = panel();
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
});
