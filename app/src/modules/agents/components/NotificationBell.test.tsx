// @vitest-environment jsdom

import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

// The Tauri bridge is the boundary: in place before any module loads, since
// the real notice opener pulls in terminal code that listens for events as it
// loads. The bell asks whether an agent's hooks are on, and keeps its notices
// with the desktop (proven against the real work.db in `src-tauri/src/bell.rs`).
await vi.hoisted(async () => {
  const { mockIPC } = await import("@tauri-apps/api/mocks");
  mockIPC(
    (cmd, args) => {
      const a = (args ?? {}) as { ids?: string[]; notice?: object };
      switch (cmd) {
        case "agent_hooks_status":
          return false;
        case "hylla_bell_add":
          return { ...a.notice, shellPid: null, at: new Date().toISOString() };
        case "hylla_bell_read":
        case "hylla_bell_clear":
          return a.ids?.length ?? 0;
        default:
          throw new Error(`the bell was asked for ${cmd}`);
      }
    },
    { shouldMockEvents: true },
  );
});

import { pendingQuestion, settleQuestion } from "@/lib/questionLink";
import {
  forgetDesktopName,
  keepDesktopName,
} from "@/modules/terminal/lib/desktopName";
import { useAgentStore } from "../store/agentStore";
import { NotificationBell } from "./NotificationBell";

beforeAll(() => {
  // jsdom ships no ResizeObserver; the popover measures its anchor.
  (globalThis as Record<string, unknown>).ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

afterEach(() => {
  cleanup();
  const left = pendingQuestion();
  if (left) settleQuestion(left);
  useAgentStore.setState({
    notifications: [],
    notificationsBarred: false,
    notificationChangesBarred: false,
  });
});

describe("an empty bell", () => {
  it("says why it is empty when the computer does not let this device see notifications", async () => {
    useAgentStore.setState({ notificationsBarred: true });
    openBell();

    expect(
      await screen.findByText(
        "Your computer does not let this device see notifications.",
      ),
    ).toBeTruthy();
    expect(
      screen.getByText(
        "To allow it, open Hylla on your computer, then Settings > Pairing > What the phone may start.",
      ),
    ).toBeTruthy();
    expect(screen.queryByText("No notifications.")).toBeNull();
  });

  // One computer is one name on a screen (DL-685 item 4): the bell names it as
  // the lines above it do.
  it("names a computer that said its name, and never calls it a second way", async () => {
    keepDesktopName("Evan's MacBook");
    try {
      useAgentStore.setState({ notificationsBarred: true });
      openBell();

      expect(
        await screen.findByText(
          "Evan's MacBook does not let this device see notifications.",
        ),
      ).toBeTruthy();
      expect(
        screen.getByText(
          "To allow it, open Hylla on Evan's MacBook, then Settings > Pairing > What the phone may start.",
        ),
      ).toBeTruthy();
      expect(screen.queryByText(/your computer/i)).toBeNull();
    } finally {
      forgetDesktopName();
    }
  });

  it("says only that there are none when the computer allows them", async () => {
    openBell();

    expect(await screen.findByText("No notifications.")).toBeTruthy();
    expect(screen.queryByText(/does not let this device/)).toBeNull();
  });
});

describe("a bell whose change the computer refused", () => {
  it("says so quietly above the notices it still shows, naming the computer", async () => {
    keepDesktopName("Evan's MacBook");
    try {
      useAgentStore.setState({
        notificationChangesBarred: true,
        notifications: [
          {
            id: "k1",
            source: "terminal",
            agent: "shell",
            kind: "command",
            tabId: 1,
            leafId: 1,
            at: Date.now(),
            read: true,
            title: "cargo",
          },
        ],
      });
      openBell();

      expect(await screen.findByText("cargo")).toBeTruthy();
      expect(
        screen.getByText(
          "Evan's MacBook does not let this device change notifications.",
        ),
      ).toBeTruthy();
      expect(
        screen.getByText(
          "To allow it, open Hylla on Evan's MacBook, then Settings > Pairing > What the phone may start.",
        ),
      ).toBeTruthy();
    } finally {
      forgetDesktopName();
    }
  });

  it("says nothing of a refusal above notices the computer allows", async () => {
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "shell",
      kind: "command",
      tabId: 1,
      leafId: 1,
      title: "cargo",
    });
    openBell();

    expect(await screen.findByText("cargo")).toBeTruthy();
    expect(screen.queryByText(/does not let this device/)).toBeNull();
    expect(screen.queryByText(/To allow it/)).toBeNull();
  });
});

const Q = "hylla.work@main/question/q1";

function openBell(onActivate = vi.fn(), onOpenElsewhere = vi.fn()) {
  render(
    <NotificationBell
      onActivate={onActivate}
      onActivateLocal={vi.fn()}
      onOpenElsewhere={onOpenElsewhere}
    />,
  );
  fireEvent.click(screen.getByTitle("Agent notifications"));
  return onActivate;
}

describe("the bell's Clear all", () => {
  it("says what it does and takes every notice out", async () => {
    for (const title of ["one", "two", "three"])
      useAgentStore.getState().pushNotification({
        source: "terminal",
        agent: "shell",
        kind: "command",
        tabId: 1,
        leafId: 1,
        title,
      });
    openBell();

    fireEvent.click(await screen.findByRole("button", { name: "Clear all" }));

    expect(useAgentStore.getState().notifications).toEqual([]);
    expect(screen.queryByText("one")).toBeNull();
    expect(screen.queryByRole("button", { name: "Clear all" })).toBeNull();
    // The list holds board notices too, and the person just emptied it.
    // One word for one thing: the list is headed "Notifications".
    expect(screen.getByText("No notifications.")).toBeTruthy();
    expect(screen.queryByText(/notices/)).toBeNull();
    expect(screen.queryByText(/No agent activity/)).toBeNull();
  });

  it("keeps focus in the list once its own button is gone", async () => {
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "shell",
      kind: "command",
      tabId: 1,
      leafId: 1,
      title: "one",
    });
    openBell();
    const clear = await screen.findByRole("button", { name: "Clear all" });
    clear.focus();
    fireEvent.click(clear);
    const panel = document.querySelector('[data-slot="popover-content"]');
    expect(panel?.contains(document.activeElement)).toBe(true);
  });

  it("is a real button, big enough to hit", async () => {
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "shell",
      kind: "command",
      tabId: 1,
      leafId: 1,
      title: "one",
    });
    openBell();
    const clear = await screen.findByRole("button", { name: "Clear all" });
    expect(clear.getAttribute("data-size")).toBe("sm");
  });

  it("shows every kept notice, however many: nothing is cut off", async () => {
    useAgentStore.setState({
      notifications: Array.from({ length: 130 }, (_, i) => ({
        id: `n${i}`,
        source: "terminal" as const,
        agent: "shell",
        kind: "command" as const,
        tabId: 1,
        leafId: 1,
        at: Date.now() - i * 1000,
        read: true,
        title: `run ${i}`,
      })),
    });
    openBell();
    // One named lookup, then a count by text: a role-and-name query over
    // 130 buttons computes every accessible name on each retry.
    await screen.findByRole("button", { name: /^run 129\b/ });
    expect(screen.getAllByText(/^run \d+$/)).toHaveLength(130);
  });
});

describe("the bell on a phone", () => {
  it("is a word button big enough to tap, saying how many are new, opening the same list", async () => {
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "shell",
      kind: "command",
      tabId: 1,
      leafId: 1,
      title: "cargo",
    });
    render(
      <NotificationBell
        touch
        onActivate={vi.fn()}
        onActivateLocal={vi.fn()}
        onOpenElsewhere={vi.fn()}
      />,
    );
    const trigger = screen.getByRole("button", { name: /^Notifications/ });
    expect(trigger.textContent).toContain("Notifications");
    expect(trigger.getAttribute("data-size")).toBe("touch");

    fireEvent.click(trigger);

    expect(await screen.findByText("cargo")).toBeTruthy();
    expect(
      screen
        .getByRole("button", { name: "Clear all" })
        .getAttribute("data-size"),
    ).toBe("touch");
    // Every row is a 44pt tap target on a phone.
    const row = screen.getByRole("button", { name: /^cargo/ });
    expect(row.className).toContain("min-h-(--touch-target)");
  });

  it("stays on the screen with a gutter, never wider than the phone", async () => {
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "shell",
      kind: "command",
      tabId: 1,
      leafId: 1,
      title: "cargo",
    });
    render(
      <NotificationBell
        touch
        onActivate={vi.fn()}
        onActivateLocal={vi.fn()}
        onOpenElsewhere={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: /^Notifications/ }));
    await screen.findByText("cargo");
    const panel = document.querySelector('[data-slot="popover-content"]');
    expect(panel?.className).toContain("w-[min(20rem,calc(100vw-2rem))]");
    expect(panel?.getAttribute("data-align")).toBe("start");
  });

  it("inside the drawer, stays inside the drawer with a gutter each side", async () => {
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "shell",
      kind: "command",
      tabId: 1,
      leafId: 1,
      title: "cargo",
    });
    render(
      <div data-slot="sheet-content" data-testid="drawer">
        <NotificationBell
          touch
          onActivate={vi.fn()}
          onActivateLocal={vi.fn()}
          onOpenElsewhere={vi.fn()}
        />
      </div>,
    );
    const drawer = screen.getByTestId("drawer");
    drawer.getBoundingClientRect = () =>
      ({
        x: 0,
        y: 0,
        left: 0,
        top: 0,
        right: 300,
        bottom: 800,
        width: 300,
        height: 800,
      }) as DOMRect;
    fireEvent.click(screen.getByRole("button", { name: /^Notifications/ }));
    await screen.findByText("cargo");
    const panel = document.querySelector(
      '[data-slot="popover-content"]',
    ) as HTMLElement;
    // 300px of drawer, less a 16px gutter on each side.
    expect(panel.style.width).toBe("268px");
  });

  it("shows a row's whole title, wrapped, so rows that start alike can be told apart", async () => {
    // Two titles that differ only past the width a phone row can show.
    const a = "Phone check: the bell keeps its notices after the app restarts";
    const b =
      "Phone check: the bell keeps its notices after Clear all on desktop";
    const c = "Phone check: cargo test finished in the bellkeep lane";
    for (const [title, kind] of [
      [a, "question"],
      [b, "comment"],
    ] as const)
      useAgentStore.getState().pushNotification({
        source: "terminal",
        agent: "orchestrator",
        kind,
        tabId: 0,
        leafId: 0,
        title,
        questionId: `hylla.work@main/${kind}/${title.length}`,
      });
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "shell",
      kind: "command",
      tabId: 1,
      leafId: 1,
      title: c,
    });
    render(
      <NotificationBell
        touch
        onActivate={vi.fn()}
        onActivateLocal={vi.fn()}
        onOpenElsewhere={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: /^Notifications/ }));
    for (const title of [a, b, c]) {
      const shown = await screen.findByText(title);
      const row = shown.closest("button") as HTMLElement;
      // Nothing in the row cuts text short, and the title may wrap.
      expect(row.querySelector(".truncate")).toBeNull();
      expect(row.classList.contains("truncate")).toBe(false);
      expect(shown.closest(".whitespace-normal")).not.toBeNull();
      expect(shown.closest(".break-words")).not.toBeNull();
    }
    // A board row's title takes the next line whole when it does not fit
    // beside its kind, never a narrow column beside it.
    for (const title of [a, b]) {
      const shown = screen.getByText(title);
      expect(shown.parentElement?.classList).toContain("flex-wrap");
    }
  });

  it("holds the scroll lock while open, so its list scrolls inside the drawer", async () => {
    // The drawer is a modal sheet that blocks touch scrolling outside itself,
    // and the list is portalled out of it: only a list that takes the lock
    // over can be scrolled to its last notice.
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "shell",
      kind: "command",
      tabId: 1,
      leafId: 1,
      title: "cargo",
    });
    render(
      <NotificationBell
        touch
        onActivate={vi.fn()}
        onActivateLocal={vi.fn()}
        onOpenElsewhere={vi.fn()}
      />,
    );
    expect(document.body.hasAttribute("data-scroll-locked")).toBe(false);
    fireEvent.click(screen.getByRole("button", { name: /^Notifications/ }));
    await screen.findByText("cargo");
    expect(document.body.hasAttribute("data-scroll-locked")).toBe(true);
  });

  it("on a desktop, leaves the page's scrolling alone", async () => {
    openBell();
    await screen.findByText("No notifications.");
    expect(document.body.hasAttribute("data-scroll-locked")).toBe(false);
  });

  it("makes every Agent alerts Enable button a 44pt tap target", async () => {
    render(
      <NotificationBell
        touch
        onActivate={vi.fn()}
        onActivateLocal={vi.fn()}
        onOpenElsewhere={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: /^Notifications/ }));
    const enables = await screen.findAllByRole("button", { name: "Enable" });
    expect(enables).toHaveLength(3);
    for (const b of enables) {
      expect(b.className).toContain("min-h-(--touch-target)");
      expect(b.className).toContain("min-w-(--touch-target)");
    }
  });

  it("gets what holds it out of the way once a row takes the person somewhere", async () => {
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "orchestrator",
      kind: "question",
      tabId: 0,
      leafId: 0,
      title: "Which lane?",
      questionId: Q,
    });
    const onWent = vi.fn();
    render(
      <NotificationBell
        touch
        onActivate={vi.fn()}
        onActivateLocal={vi.fn()}
        onOpenElsewhere={vi.fn()}
        onWent={onWent}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: /^Notifications/ }));
    fireEvent.click(await screen.findByText("Which lane?"));
    expect(onWent).toHaveBeenCalledTimes(1);
  });
});

describe("a notice another page kept", () => {
  it("opens its terminal by the desktop's terminal number, never by tab numbers", async () => {
    useAgentStore.setState({
      notifications: [
        {
          id: "k1",
          source: "terminal",
          agent: "claude",
          kind: "attention",
          tabId: 0,
          leafId: 0,
          at: Date.now(),
          read: false,
          session: 41,
          shellPid: 9001,
          elsewhere: true,
        },
      ],
    });
    const onOpenElsewhere = vi.fn();
    const onActivate = openBell(vi.fn(), onOpenElsewhere);

    fireEvent.click(await screen.findByRole("button", { name: /needs input/ }));

    expect(onOpenElsewhere).toHaveBeenCalledWith({
      session: 41,
      shellPid: 9001,
    });
    expect(onActivate).not.toHaveBeenCalled();
    expect(useAgentStore.getState().notifications).toEqual([]);
  });
});

describe("a bell row", () => {
  it("for a board question opens that question, never a terminal", async () => {
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "orchestrator",
      kind: "question",
      tabId: 0,
      leafId: 0,
      title: "Which lane?",
      questionId: Q,
    });
    const onActivate = openBell();

    fireEvent.click(await screen.findByText("Which lane?"));

    // Straight to the board, which reads itself for it: the question waits
    // for the board to open it, and no terminal moved.
    expect(pendingQuestion()?.id).toBe(Q);
    expect(onActivate).not.toHaveBeenCalled();
  });

  it("for a terminal goes to that terminal", async () => {
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "shell",
      kind: "command",
      tabId: 4,
      leafId: 5,
      title: "cargo",
    });
    const onActivate = openBell();

    fireEvent.click(await screen.findByText("cargo"));

    expect(onActivate).toHaveBeenCalledWith(4, 5);
    expect(pendingQuestion()).toBeNull();
  });

  it("says first that it is a question or a comment, and only the title is cut short", async () => {
    const long =
      "A card title long enough that the row cannot show all of it at once";
    for (const kind of ["question", "comment"] as const)
      useAgentStore.getState().pushNotification({
        source: "terminal",
        agent: "orchestrator",
        kind,
        tabId: 0,
        leafId: 0,
        title: long,
        questionId: `hylla.work@main/${kind}/x`,
      });
    openBell();

    for (const kind of ["Question", "Comment"]) {
      const row = await screen.findByRole("button", {
        name: new RegExp(`^${kind} · ${long}`),
      });
      const said = within(row).getByText(kind);
      // The kind sits outside the part that is cut short, which holds the
      // title alone.
      expect(said.closest(".truncate")).toBeNull();
      expect(within(row).getByText(long).classList).toContain("truncate");
    }
  });

  it("says an add of the developer to a card in its own words, never as a comment, and opens the card", async () => {
    const CARD_ID = "hylla.work@main/card/release";
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "orchestrator",
      kind: "comment",
      tabId: 0,
      leafId: 0,
      title: "Release name",
      questionId: CARD_ID,
    });
    const onActivate = openBell();
    const row = await screen.findByRole("button", {
      name: /^You were added to a card · Release name/,
    });
    expect(row.textContent).not.toContain("Comment");
    fireEvent.click(row);
    expect(pendingQuestion()).toMatchObject({ id: CARD_ID, what: "card" });
    expect(onActivate).not.toHaveBeenCalled();
  });

  it("leaves the list once it is opened, and the others stay", async () => {
    const push = (title: string, questionId?: string) =>
      useAgentStore.getState().pushNotification({
        source: "terminal",
        agent: "orchestrator",
        kind: questionId === undefined ? "command" : "question",
        tabId: 4,
        leafId: 5,
        title,
        questionId,
      });
    push("cargo");
    push("Which lane?", Q);
    push("Ship it?", "hylla.work@main/question/q2");
    openBell();

    fireEvent.click(await screen.findByText("Which lane?"));
    expect(useAgentStore.getState().notifications.map((n) => n.title)).toEqual([
      "Ship it?",
      "cargo",
    ]);

    fireEvent.click(screen.getByTitle("Agent notifications"));
    expect(screen.queryByText("Which lane?")).toBeNull();
    fireEvent.click(await screen.findByText("cargo"));
    expect(useAgentStore.getState().notifications.map((n) => n.title)).toEqual([
      "Ship it?",
    ]);
  });
});

describe("the bell's question notices", () => {
  it("leave once their question is opened or answered, whoever does it", async () => {
    const { dropAnsweredQuestions, dropOpenedQuestions } =
      await vi.importActual<typeof import("@/modules/notices/bell")>(
        "@/modules/notices/bell",
      );
    const push = (questionId: string) =>
      useAgentStore.getState().pushNotification({
        source: "terminal",
        agent: "orchestrator",
        kind: "question",
        tabId: 0,
        leafId: 0,
        title: questionId,
        questionId,
      });
    push("q-open");
    push("q-answered");
    push("q-unread");
    push("q-not-on-board");
    const ids = () =>
      useAgentStore.getState().notifications.map((n) => n.questionId);

    dropOpenedQuestions(["q-open"]);
    expect(ids()).toEqual(["q-not-on-board", "q-unread", "q-answered"]);

    const question = (id: string, answered: boolean) => ({
      id,
      author: "orchestrator",
      title: null,
      body: "?",
      caused_by: null,
      answers: answered ? [{ id: "a", author: "developer", body: "yes" }] : [],
    });
    dropAnsweredQuestions({
      columns: [],
      runs: [],
      cards: [],
      free_cards: [
        {
          id: "card",
          title: "Card",
          column: "waiting_on_human",
          branch: null,
          body: "",
          version: "v1",
          author: "orchestrator",
          created_seq: 1,
          topped_seq: 1,
          updated_seq: 1,
          comments: [],
          questions: [
            question("q-answered", true),
            question("q-unread", false),
          ],
          outcomes: [],
        },
      ],
    });
    // A question the read does not show is kept: it may predate the ask.
    expect(ids()).toEqual(["q-not-on-board", "q-unread"]);
  });
});
