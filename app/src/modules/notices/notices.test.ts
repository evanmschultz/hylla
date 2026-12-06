// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import path from "node:path";
import type { KanbanBoard, KanbanQuestion } from "@/lib/hylla/types";
import { useAgentStore } from "@/modules/agents/store/agentStore";
import {
  clockMark,
  commandEnded,
  commandForgotten,
  commandStarted,
  type FinishedCommand,
  onCommandFinished,
} from "@/modules/terminal/lib/commandClock";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { NoticeOutcome, NoticeRequest, PostFailure } from "./api";
import { sendNotice } from "./send";
import {
  commandNotice,
  formatDuration,
  newItems,
  openQuestions,
  othersComments,
  PRIVATE_TITLE,
  privateNotice,
  programName,
  SHIPPED_QUESTION_POLL_MS,
} from "./text";

/** Why the desktop's system notice outside the Notices choices fails. */
const systemNotice = vi.hoisted(() => ({ failure: null as unknown }));

// The desktop keeps the bell's notices (proven against the real work.db in
// `src-tauri/src/bell.rs`); here its commands answer as it does.
await vi.hoisted(async () => {
  const { mockIPC } = await import("@tauri-apps/api/mocks");
  mockIPC((cmd, args) => {
    const a = (args ?? {}) as { ids?: string[]; notice?: object };
    switch (cmd) {
      case "hylla_bell_add":
        return { ...a.notice, shellPid: null, at: new Date().toISOString() };
      case "hylla_bell_read":
      case "hylla_bell_clear":
        return a.ids?.length ?? 0;
      case "hylla_system_notice":
        throw systemNotice.failure;
      default:
        throw new Error(`the notices were asked for ${cmd}`);
    }
  });
});

const toast = vi.hoisted(() => {
  const fn = vi.fn() as ReturnType<typeof vi.fn> & {
    error: ReturnType<typeof vi.fn>;
  };
  fn.error = vi.fn();
  return fn;
});
vi.mock("sonner", () => ({ toast }));

beforeEach(() => {
  toast.mockClear();
  toast.error.mockClear();
  useAgentStore.setState({ notifications: [] });
});

describe("command clock", () => {
  it("times a command from its start mark to its end mark", () => {
    const seen: FinishedCommand[] = [];
    const stop = onCommandFinished((c) => seen.push(c));
    commandStarted(7, "cargo test", 1_000);
    commandEnded(7, 0, 91_000);
    stop();
    expect(seen).toEqual([
      { leafId: 7, durationMs: 90_000, command: "cargo test", exitCode: 0 },
    ]);
  });

  it("reports nothing for an end with no start, or a start it was told to forget", () => {
    const seen: FinishedCommand[] = [];
    const stop = onCommandFinished((c) => seen.push(c));
    // zsh writes D at every prompt, the first one included.
    commandEnded(8, 0, 5_000);
    commandStarted(8, "sleep 60", 1_000);
    commandForgotten(8);
    commandEnded(8, 0, 90_000);
    stop();
    expect(seen).toEqual([]);
  });

  // A mirrored leaf's commands are the desktop's to time, a replay's marks
  // are history, and a start inside a running command is its output.
  it("times only the local shell's own marks", () => {
    const seen: FinishedCommand[] = [];
    const stop = onCommandFinished((c) => seen.push(c));
    clockMark(9, true, { command: "sleep 90" }, { skip: true }, 1_000);
    clockMark(9, false, { exitCode: 0 }, { skip: true }, 91_000);
    expect(seen).toEqual([]);

    clockMark(9, true, { command: "ssh host" }, { skip: false }, 1_000);
    clockMark(9, true, { nested: true }, { skip: false }, 30_000);
    clockMark(9, false, { exitCode: 0 }, { skip: false }, 91_000);
    // A mirror starts timing mid-command: it forgets rather than finishes.
    clockMark(9, true, { command: "top" }, { skip: false }, 100_000);
    clockMark(9, false, { exitCode: 0 }, { skip: true }, 200_000);
    clockMark(9, false, { exitCode: 0 }, { skip: false }, 201_000);
    stop();
    expect(seen).toEqual([
      { leafId: 9, durationMs: 90_000, command: "ssh host", exitCode: 0 },
    ]);
  });
});

describe("notice text", () => {
  it("is short and plain", () => {
    expect(formatDuration(45_000)).toBe("45 s");
    expect(formatDuration(180_000)).toBe("3 min");
    // Never rounded up past what ran: a 90 s command is not "2 min".
    expect(formatDuration(90_000)).toBe("1 min 30 s");
    expect(formatDuration(59_600)).toBe("1 min");
    expect(formatDuration(600_000)).toBe("10 min");
    expect(formatDuration(3_900_000)).toBe("1 h 5 min");
    expect(programName("/usr/bin/make -j8 all")).toBe("make");
    expect(programName(null)).toBeNull();
    expect(
      commandNotice(
        {
          leafId: 1,
          durationMs: 125_000,
          command: "cargo test",
          exitCode: 101,
        },
        "api",
      ),
    ).toEqual({
      title: "cargo failed",
      body: "2 min 5 s · api",
      label: "cargo",
      failed: true,
    });
    expect(
      commandNotice(
        { leafId: 1, durationMs: 40_000, command: null, exitCode: null },
        "api",
      ).title,
    ).toBe("A command finished");
  });

  // A line can start with a secret the shell hands the program; a notice
  // shows on a locked screen, stays in Notification Center and reaches the
  // phone, so it names the program and nothing before it.
  it("never names what a command line sets before its program", () => {
    expect(
      programName("GITHUB_TOKEN=ghp_probeSECRET123 gh release create"),
    ).toBe("gh");
    expect(programName("A=1 B='two words' cargo test")).toBe("cargo");
    expect(programName("env -i TOKEN=abc /usr/bin/make all")).toBe("make");
    expect(programName("env TOKEN=abc")).toBeNull();
    expect(programName("TOKEN=abc")).toBeNull();
    const leaked = commandNotice(
      {
        leafId: 1,
        durationMs: 40_000,
        command: "API_KEY=sk-live-123 ./deploy.sh",
        exitCode: 0,
      },
      "api",
    );
    expect(JSON.stringify(leaked)).not.toContain("sk-live-123");
    expect(leaked.title).toBe("deploy.sh finished");
  });

  it("names only a plain program word, never other text in its place", () => {
    expect(programName("'rm -rf' x")).toBeNull();
    expect(programName("$(curl evil) x")).toBeNull();
    expect(programName("x".repeat(65))).toBeNull();
    expect(programName("python3.12 -m http.server")).toBe("python3.12");
    expect(programName("g++ main.cc")).toBe("g++");
  });

  it("that leaves the app for a private tab is its fixed words and nothing else", () => {
    for (const kind of ["attention", "long_command"] as const) {
      expect(privateNotice(kind)).toEqual({
        title: PRIVATE_TITLE[kind],
        body: "",
      });
      expect(PRIVATE_TITLE[kind].trim()).not.toBe("");
    }
  });
});

describe("the question poller's fallback cadence", () => {
  it("is the shipped one", () => {
    const seed = JSON.parse(
      readFileSync(
        path.resolve(
          __dirname,
          "../../../../crates/hylla-settings/seed/notices.json",
        ),
        "utf8",
      ),
    ) as { question_poll_ms: number };
    expect(SHIPPED_QUESTION_POLL_MS).toBe(seed.question_poll_ms);
  });
});

describe("which questions are news", () => {
  const open = [question("q1", "orchestrator", false)];

  it("the first good read is only a baseline", () => {
    expect(newItems(open, null, false)).toEqual([]);
  });

  it("after that, only questions not seen before", () => {
    const later = [...open, question("q2", "orchestrator", false)];
    expect(newItems(later, new Set(["q1"]), false).map((q) => q.id)).toEqual([
      "q2",
    ]);
  });

  it("a question asked while the first read was failing is still news", () => {
    expect(newItems(open, null, true).map((q) => q.id)).toEqual(["q1"]);
  });
});

describe("others' comments", () => {
  it("are every comment the developer did not write, named by its card", () => {
    const entry = (id: string, author: string) => ({ id, author, body: "b" });
    const board: KanbanBoard = {
      columns: [],
      runs: [],
      cards: [
        {
          id: "c1",
          run_id: "r",
          step_key: "build",
          column: "x",
          author: "runtime",
          created_seq: 1,
          topped_seq: 1,
          updated_seq: 1,
          comments: [entry("m1", "agent")],
          questions: [],
          outcomes: [],
        },
      ],
      free_cards: [
        {
          id: "c2",
          title: "TestFlight",
          column: "x",
          branch: null,
          body: "",
          version: "v",
          author: "orchestrator",
          created_seq: 2,
          topped_seq: 2,
          updated_seq: 2,
          comments: [entry("m2", "developer"), entry("m3", "orchestrator")],
          questions: [],
          outcomes: [],
        },
      ],
    };
    expect(othersComments(board)).toEqual([
      { id: "m1", author: "agent", card: "build" },
      { id: "m3", author: "orchestrator", card: "TestFlight" },
    ]);
  });
});

function question(
  id: string,
  author: string,
  answered: boolean,
): KanbanQuestion {
  return {
    id,
    author,
    title: id,
    body: "",
    caused_by: null,
    answers: answered
      ? [{ id: `${id}-a`, author: "developer", body: "ok" }]
      : [],
  };
}

describe("open questions", () => {
  it("are the unanswered ones the developer did not write, on run and free cards", () => {
    const card = (questions: KanbanQuestion[]) => ({
      id: "c",
      run_id: "r",
      step_key: "s",
      column: "x",
      author: "runtime",
      created_seq: 1,
      topped_seq: 1,
      updated_seq: 1,
      comments: [],
      questions,
      outcomes: [],
    });
    const board: KanbanBoard = {
      columns: [],
      runs: [],
      cards: [card([question("q1", "orchestrator", false)])],
      free_cards: [
        {
          ...card([
            question("q2", "orchestrator", true),
            question("q3", "developer", false),
            question("q4", "orchestrator", false),
          ]),
          title: "t",
          branch: null,
          body: "",
          version: "v",
        },
      ],
    };
    expect(openQuestions(board).map((q) => q.id)).toEqual(["q1", "q4"]);
  });
});

function request(): NoticeRequest {
  return {
    kind: "long_command",
    title: "cargo finished",
    body: "3 min · api",
    durationMs: 180_000,
    target: { kind: "terminal", tabId: 2, leafId: 5, session: 9 },
    windowFocused: true,
    looking: false,
    private: false,
    idle: false,
  };
}

const outcome = (o: Partial<NoticeOutcome>): NoticeOutcome => ({
  desktop: "system",
  desktopError: null,
  phone: "desktop_in_use",
  phoneError: null,
  boardUnchecked: false,
  ...o,
});

describe("the in-app half of a notice", () => {
  it("lists every notice in the bell, and one the person is looking at as read", async () => {
    await sendNotice(
      request(),
      { agent: "shell", label: "cargo", onOpen: vi.fn() },
      async () => outcome({ desktop: "seen" }),
    );
    await sendNotice(
      request(),
      { agent: "shell", label: "cargo", onOpen: vi.fn() },
      async () => outcome({ desktop: "off" }),
    );
    const bell = useAgentStore.getState().notifications;
    // The desktop terminal's number goes with it: after a relaunch, or on
    // the phone, it is how the notice finds its terminal.
    expect(
      bell.map((n) => [n.kind, n.title, n.read, n.leafId, n.session]),
    ).toEqual([
      ["command", "cargo", false, 5, 9],
      ["command", "cargo", true, 5, 9],
    ]);
  });

  it("toasts only when Hylla is focused on something else", async () => {
    const onOpen = vi.fn();
    await sendNotice(request(), { agent: "shell", onOpen }, async () =>
      outcome({ desktop: "in_app" }),
    );
    expect(toast).toHaveBeenCalledTimes(1);
    toast.mock.calls[0][1].action.onClick();
    expect(onOpen).toHaveBeenCalled();
    await sendNotice(request(), { agent: "shell", onOpen }, async () =>
      outcome({ desktop: "system" }),
    );
    expect(toast).toHaveBeenCalledTimes(1);
  });

  it("names a private tab's command in its own toast, never in what it sends", async () => {
    const post = vi.fn(async (_r: NoticeRequest) =>
      outcome({ desktop: "in_app" }),
    );
    await sendNotice(
      { ...request(), ...privateNotice("long_command"), private: true },
      {
        agent: "shell",
        label: "cargo",
        text: { title: "cargo finished", body: "3 min · api" },
        onOpen: vi.fn(),
      },
      post,
    );
    expect(JSON.stringify(post.mock.calls[0][0])).not.toMatch(/cargo|api/);
    expect(toast).toHaveBeenCalledWith(
      "cargo finished",
      expect.objectContaining({ description: "3 min · api" }),
    );
  });

  it("drops only what is not a notice on either device", async () => {
    await sendNotice(request(), { agent: "shell", onOpen: vi.fn() }, async () =>
      outcome({ desktop: "short", phone: "short" }),
    );
    expect(useAgentStore.getState().notifications).toEqual([]);
    await sendNotice(request(), { agent: "shell", onOpen: vi.fn() }, async () =>
      outcome({ desktop: "short", phone: "sent" }),
    );
    expect(useAgentStore.getState().notifications).toHaveLength(1);
  });

  it("says loudly when the phone was not told or the notice was refused", async () => {
    await sendNotice(request(), { agent: "shell", onOpen: vi.fn() }, async () =>
      outcome({
        phone: "failed",
        phoneError: "notify sink refused the push: HTTP 500",
      }),
    );
    expect(toast.error).toHaveBeenLastCalledWith("Your device was not told.", {
      description: "notify sink refused the push: HTTP 500",
    });
    const result = await sendNotice(
      request(),
      { agent: "shell", onOpen: vi.fn() },
      async () => {
        throw new Error(
          "The Notices setting is missing. Set it again in Settings.",
        );
      },
    );
    expect(result).toBeNull();
    expect(toast.error).toHaveBeenLastCalledWith(
      "A notice could not be sent.",
      {
        description:
          "The Notices setting is missing. Set it again in Settings.",
      },
    );
  });

  // The system notice would not show, yet the phone was told: the person
  // hears about the desktop's failure, the notice is still in the bell, and
  // a phone failure beside it is said too.
  it("says when this computer's notice did not show, apart from the phone", async () => {
    const failed = {
      kind: "failed",
      message: "Notification Center refused it",
    } as const;
    await sendNotice(request(), { agent: "shell", onOpen: vi.fn() }, async () =>
      outcome({ desktopError: failed, phone: "sent" }),
    );
    expect(toast.error).toHaveBeenCalledTimes(1);
    expect(toast.error).toHaveBeenLastCalledWith(
      "This computer's notice did not show.",
      { description: "Notification Center refused it" },
    );
    expect(useAgentStore.getState().notifications).toHaveLength(1);

    toast.error.mockClear();
    await sendNotice(request(), { agent: "shell", onOpen: vi.fn() }, async () =>
      outcome({
        desktopError: failed,
        phone: "failed",
        phoneError: "notify sink refused the push: HTTP 500",
      }),
    );
    expect(toast.error.mock.calls.map((c) => c[0])).toEqual([
      "This computer's notice did not show.",
      "Your device was not told.",
    ]);
  });

  // A refusal stands until the person or the build changes it, so this run
  // says it once, whether a Notices notice or another system notice met it
  // first. A failure of one post may not repeat, so it is said each time.
  it("says a standing refusal once per run across every system notice, and any other failure each time", async () => {
    const cases: { label: string; failure: PostFailure; toasts: number }[] = [
      {
        label: "notices turned off in System Settings",
        failure: { kind: "refused", message: "System Settings say no" },
        toasts: 1,
      },
      {
        label: "no notification center",
        failure: { kind: "no_centre", message: "not an app bundle" },
        toasts: 1,
      },
      {
        label: "macOS still asking whether Hylla may show notices",
        failure: { kind: "asking", message: "answer macOS's ask" },
        toasts: 1,
      },
      {
        label: "the main thread did not take it in time",
        failure: { kind: "timed_out", message: "not in time" },
        toasts: 4,
      },
      {
        label: "this one post failed",
        failure: { kind: "failed", message: "it broke" },
        toasts: 4,
      },
    ];
    for (const { label, failure, toasts } of cases) {
      vi.resetModules();
      const send = (await import("./send")).sendNotice;
      const { osNotify } = await import("@/modules/agents/lib/notify");
      toast.error.mockClear();
      systemNotice.failure = failure;
      for (let i = 0; i < 2; i++) {
        await send(request(), { agent: "shell", onOpen: vi.fn() }, async () =>
          outcome({ desktopError: failure, phone: "sent" }),
        );
        await osNotify("A device wants to pair", "");
      }
      expect(toast.error, label).toHaveBeenCalledTimes(toasts);
      expect(toast.error, label).toHaveBeenLastCalledWith(
        "This computer's notice did not show.",
        { description: failure.message },
      );
    }
  });

  // The desktop could not read the board, so it pushed rather than risk
  // silence. The person gets one plain line; the reason stays in the log.
  it("says plainly when the phone was told without checking the board", async () => {
    await sendNotice(request(), { agent: "shell", onOpen: vi.fn() }, async () =>
      outcome({ phone: "sent", boardUnchecked: true }),
    );
    expect(toast).toHaveBeenLastCalledWith(
      "Couldn't check the board, so your device was told anyway.",
    );
    expect(toast.error).not.toHaveBeenCalled();

    toast.mockClear();
    await sendNotice(request(), { agent: "shell", onOpen: vi.fn() }, async () =>
      outcome({ phone: "sent" }),
    );
    expect(toast).not.toHaveBeenCalled();
  });

  it("lists a failed command in the bell as failed, never as finished", async () => {
    await sendNotice(
      request(),
      { agent: "shell", label: "cargo", failed: true, onOpen: vi.fn() },
      async () => outcome({}),
    );
    await sendNotice(
      request(),
      { agent: "shell", label: "cargo", onOpen: vi.fn() },
      async () => outcome({}),
    );
    expect(
      useAgentStore.getState().notifications.map((n) => [n.kind, n.title]),
    ).toEqual([
      ["command", "cargo"],
      ["error", "cargo"],
    ]);
  });

  it("lists a board question in the bell with the question it opens", async () => {
    await sendNotice(
      {
        ...request(),
        kind: "question",
        durationMs: null,
        target: { kind: "question", questionId: "hylla.work@main/question/q1" },
      },
      { agent: "orchestrator", label: "Which lane?", onOpen: vi.fn() },
      async () => outcome({ phone: "by_board" }),
    );
    const [row] = useAgentStore.getState().notifications;
    expect([row.kind, row.questionId, row.title]).toEqual([
      "question",
      "hylla.work@main/question/q1",
      "Which lane?",
    ]);
  });
});
