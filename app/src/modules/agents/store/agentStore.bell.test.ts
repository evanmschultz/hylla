// @vitest-environment jsdom

/**
 * The bell's notices are kept by the desktop in work.db, so the store writes
 * each change there and reads the one list back. The Tauri bridge is the
 * boundary: the desktop's own commands are proven against the real work.db
 * in `src-tauri/src/bell.rs`.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type Call = { cmd: string; args: Record<string, unknown> };
const calls: Call[] = [];
let listed: unknown[] = [];
let failing: string | null = null;
/** What `failing` rejects with: by default the desktop's own refusal. */
let failure: () => unknown = () => new Error(`${failing} is down`);
/** What the person reads when the desktop itself failed: plain words only. */
const DESKTOP_FAILED = "Something went wrong on your computer. Try again soon.";

await vi.hoisted(async () => {
  const { mockIPC } = await import("@tauri-apps/api/mocks");
  mockIPC((cmd, args) => {
    const g = globalThis as unknown as {
      __bell: (cmd: string, args: Record<string, unknown>) => unknown;
    };
    return g.__bell(cmd, (args ?? {}) as Record<string, unknown>);
  });
});

(globalThis as Record<string, unknown>).__bell = (
  cmd: string,
  args: Record<string, unknown>,
) => {
  calls.push({ cmd, args });
  if (cmd === failing) throw failure();
  switch (cmd) {
    case "hylla_bell_list":
      return listed;
    case "hylla_bell_add":
      return {
        ...(args.notice as object),
        shellPid: null,
        at: "2026-10-11T12:00:00Z",
      };
    case "hylla_bell_read":
    case "hylla_bell_clear":
      return (args.ids as string[]).length;
    default:
      throw new Error(`the store asked for ${cmd}`);
  }
};

const { toastError } = vi.hoisted(() => ({ toastError: vi.fn() }));
vi.mock("sonner", () => ({
  toast: Object.assign(vi.fn(), { error: toastError }),
}));

import { stubDraftStorage } from "@/lib/fieldDraft.test-support";
import { setLinkStatus } from "@/lib/remote/linkStatus";
import { RemoteError } from "@/lib/remote/rpcClient";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
import { PAGE_ORIGIN } from "../lib/bellApi";
import { bellSettled, useAgentStore } from "./agentStore";

/** The link dropped under a call already sent: the desktop may have run it. */
const droppedUnder = () =>
  new RemoteError(
    "disconnected",
    "link to the desktop failed: websocket failed: IO error: Broken pipe (os error 32)",
  );

const of = (cmd: string) => calls.filter((c) => c.cmd === cmd);

function push(over: Partial<{ kind: string; questionId: string }> = {}) {
  useAgentStore.getState().pushNotification({
    source: "terminal",
    agent: "claude",
    kind: "finished",
    tabId: 3,
    leafId: 7,
    session: 41,
    ...over,
  } as Parameters<
    ReturnType<typeof useAgentStore.getState>["pushNotification"]
  >[0]);
}

function stored(id: string, over: Record<string, unknown> = {}) {
  return {
    id,
    source: "terminal",
    agent: "codex",
    kind: "attention",
    tabId: 5,
    leafId: 6,
    session: 12,
    shellPid: 4321,
    title: null,
    questionId: null,
    origin: "another-page",
    at: "2026-10-11T11:00:00Z",
    read: false,
    ...over,
  };
}

beforeEach(() => {
  calls.length = 0;
  listed = [];
  failing = null;
  failure = () => new Error(`${failing} is down`);
  toastError.mockClear();
  // A fresh device store per spec; a relaunch inside one spec keeps it.
  stubDraftStorage();
  useAgentStore.setState({
    notifications: [],
    notificationsBarred: false,
    notificationChangesBarred: false,
  });
  // Each spec starts with the link away, so its own "live" is a change.
  setLinkStatus("lost");
});

afterEach(async () => {
  await bellSettled();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("the bell's store", () => {
  it("keeps every notice: no limit drops the oldest", async () => {
    for (let i = 0; i < 120; i++) push();
    expect(useAgentStore.getState().notifications).toHaveLength(120);
    await bellSettled();
    expect(of("hylla_bell_add")).toHaveLength(120);
  });

  it("shows every kept notice it reads back: no limit drops any", async () => {
    // Read back after a relaunch, and on the phone: well past any page size.
    listed = Array.from({ length: 130 }, (_, i) =>
      stored(`k${i}`, {
        at: new Date(
          Date.parse("2026-10-11T11:00:00Z") + i * 1000,
        ).toISOString(),
      }),
    );
    await useAgentStore.getState().loadNotifications();
    const ids = useAgentStore.getState().notifications.map((n) => n.id);
    expect(ids).toHaveLength(130);
    expect(new Set(ids)).toEqual(
      new Set(listed.map((b) => (b as { id: string }).id)),
    );
  });

  it("saves a notice under the id it shows, from this page", async () => {
    push();
    const [shown] = useAgentStore.getState().notifications;
    await bellSettled();
    const [sent] = of("hylla_bell_add");
    expect(sent.args.notice).toMatchObject({
      id: shown.id,
      source: "terminal",
      agent: "claude",
      kind: "finished",
      tabId: 3,
      leafId: 7,
      session: 41,
      origin: PAGE_ORIGIN,
      read: false,
    });
  });

  it("clears what is opened, what Clear all shows, and dealt-with questions", async () => {
    push();
    push({ kind: "question", questionId: "q1" });
    push();
    await bellSettled();
    const [c, q, a] = useAgentStore.getState().notifications.map((n) => n.id);

    useAgentStore.getState().dismissNotification(a);
    useAgentStore.getState().dropQuestionNotifications(["q1"]);
    await bellSettled();
    expect(of("hylla_bell_clear").map((x) => x.args.ids)).toEqual([[a], [q]]);

    useAgentStore.getState().clearNotifications();
    expect(useAgentStore.getState().notifications).toEqual([]);
    await bellSettled();
    const clears = of("hylla_bell_clear");
    expect(clears[clears.length - 1].args.ids).toEqual([c]);
  });

  it("marks read only what was unread", async () => {
    push();
    useAgentStore.getState().pushNotification({
      source: "terminal",
      agent: "claude",
      kind: "finished",
      tabId: 1,
      leafId: 1,
      read: true,
    });
    await bellSettled();
    const shown = useAgentStore.getState().notifications;
    const unread = shown[shown.length - 1].id;
    useAgentStore.getState().markAllRead();
    await bellSettled();
    expect(of("hylla_bell_read").map((x) => x.args.ids)).toEqual([[unread]]);
  });

  it("reads the kept list: another page's tab numbers mean nothing here", async () => {
    listed = [
      stored("b", { at: "2026-10-11T11:00:01Z" }),
      stored("a", { origin: PAGE_ORIGIN, read: true }),
    ];
    await useAgentStore.getState().loadNotifications();
    const [b, a] = useAgentStore.getState().notifications;
    expect(b).toMatchObject({
      id: "b",
      agent: "codex",
      kind: "attention",
      tabId: 0,
      leafId: 0,
      session: 12,
      shellPid: 4321,
      elsewhere: true,
      read: false,
      at: Date.parse("2026-10-11T11:00:01Z"),
    });
    expect(b.title).toBeUndefined();
    expect(a).toMatchObject({ id: "a", tabId: 5, leafId: 6, read: true });
    expect(a.elsewhere).toBeFalsy();
  });

  it("a read taken while a clear is on its way does not bring the notice back", async () => {
    listed = [stored("x"), stored("y")];
    await useAgentStore.getState().loadNotifications();
    useAgentStore.getState().dismissNotification("x");
    // The list the desktop answers before the clear lands still holds it.
    await useAgentStore.getState().loadNotifications();
    expect(useAgentStore.getState().notifications.map((n) => n.id)).toEqual([
      "y",
    ]);
  });

  it("a write that fails says so and shows the kept list again", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    listed = [stored("x")];
    await useAgentStore.getState().loadNotifications();
    failing = "hylla_bell_clear";
    useAgentStore.getState().dismissNotification("x");
    expect(useAgentStore.getState().notifications).toEqual([]);
    await bellSettled();
    await vi.waitFor(() =>
      expect(useAgentStore.getState().notifications.map((n) => n.id)).toEqual([
        "x",
      ]),
    );
    expect(toastError).toHaveBeenCalledWith(
      "Your notifications could not be cleared.",
      { description: DESKTOP_FAILED },
    );
    // The desktop's own words go to the log, never to the person.
    expect(logged).toHaveBeenCalledWith(
      expect.stringContaining("could not be cleared"),
      "hylla_bell_clear is down",
    );
    vi.restoreAllMocks();
  });

  it("a list read while the link is away says nothing: the banner already does", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    push();
    await bellSettled();
    failing = "hylla_bell_list";
    for (const away of [
      () => new RemoteNotConnected("hylla_bell_list"),
      droppedUnder,
      () => new RemoteError("protocol", "desktop sent a non-binary rpc frame"),
    ]) {
      failure = away;
      await useAgentStore.getState().loadNotifications();
    }
    expect(useAgentStore.getState().notifications).toHaveLength(1);
    expect(toastError).not.toHaveBeenCalled();
  });

  /**
   * The computer's list does not let this device use the bell: its owner's
   * choice, or an older computer. Nothing went wrong there, so no toast says
   * it did; the bell says why it is empty until a read goes through.
   */
  it("a bell the computer's list does not allow is no error: the bell is marked barred, then cleared by a read", async () => {
    const warned = vi.spyOn(console, "warn").mockImplementation(() => {});
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    failing = "hylla_bell_list";
    const seen: boolean[] = [];
    for (const words of [
      '"hylla_bell_list" is not declared in Settings > Pairing > What the phone may start',
      '"hylla_bell_list" is declared in Settings > Pairing > What the phone may start but is not yet remotable',
    ]) {
      useAgentStore.setState({ notificationsBarred: false });
      failure = () => words;
      await useAgentStore.getState().loadNotifications();
      seen.push(useAgentStore.getState().notificationsBarred);
    }
    failing = "hylla_bell_add";
    failure = () =>
      '"hylla_bell_add" is not declared in Settings > Pairing > What the phone may start';
    useAgentStore.setState({ notificationsBarred: false });
    push();
    await bellSettled();
    seen.push(useAgentStore.getState().notificationChangesBarred);

    failing = null;
    listed = [stored("y")];
    await useAgentStore.getState().loadNotifications();

    expect([seen, useAgentStore.getState().notificationsBarred]).toEqual([
      [true, true, true],
      false,
    ]);
    expect(toastError).not.toHaveBeenCalled();
    expect(logged).not.toHaveBeenCalled();
    // Why, for whoever reads the phone's log: the computer's own words.
    expect(warned.mock.calls.map((c) => String(c[0]))).toEqual([
      "[hylla] bell: notices not read; this device is not allowed to:",
      "[hylla] bell: notices not read; this device is not allowed to:",
      "[hylla] bell: notices not saved; this device is not allowed to:",
    ]);
    vi.restoreAllMocks();
  });

  /**
   * A change the computer's list refused was never kept: the bell shows the
   * kept list again, and keeps saying why, quietly, through later good reads
   * until a change goes through.
   */
  it("a refused change shows the kept list again, and the bell keeps saying why", async () => {
    const warned = vi.spyOn(console, "warn").mockImplementation(() => {});
    listed = [stored("x")];
    await useAgentStore.getState().loadNotifications();
    const ids = () => useAgentStore.getState().notifications.map((n) => n.id);

    failing = "hylla_bell_add";
    failure = () =>
      '"hylla_bell_add" is not declared in Settings > Pairing > What the phone may start';
    push();
    expect(ids()).toHaveLength(2);
    await bellSettled();
    await vi.waitFor(() => expect(ids()).toEqual(["x"]));

    failing = "hylla_bell_clear";
    failure = () =>
      '"hylla_bell_clear" is not declared in Settings > Pairing > What the phone may start';
    useAgentStore.getState().dismissNotification("x");
    expect(ids()).toEqual([]);
    await bellSettled();
    await vi.waitFor(() => expect(ids()).toEqual(["x"]));

    failing = null;
    await useAgentStore.getState().loadNotifications();
    expect([
      ids(),
      useAgentStore.getState().notificationChangesBarred,
      toastError.mock.calls.length,
    ]).toEqual([["x"], true, 0]);
    expect(warned).toHaveBeenCalled();

    // A change that goes through says the computer allows it now.
    push();
    await bellSettled();
    expect(useAgentStore.getState().notificationChangesBarred).toBe(false);
    vi.restoreAllMocks();
  });

  /**
   * A computer that lists nothing refuses the read that would show the kept
   * list again, so the bell itself must take out what was never kept, and
   * only that.
   */
  it("a change refused while the list is refused too shows nothing the computer never kept", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const g = globalThis as unknown as {
      __bell: (cmd: string, args: Record<string, unknown>) => unknown;
    };
    const answer = g.__bell;
    const refusedNow = new Set([
      "hylla_bell_list",
      "hylla_bell_add",
      "hylla_bell_read",
    ]);
    g.__bell = (cmd, args) => {
      if (!refusedNow.has(cmd)) return answer(cmd, args);
      calls.push({ cmd, args });
      throw `"${cmd}" is not declared in Settings > Pairing > What the phone may start`;
    };
    try {
      useAgentStore.setState({
        notifications: [
          {
            id: "x",
            source: "terminal",
            agent: "shell",
            kind: "command",
            tabId: 1,
            leafId: 1,
            at: Date.now() - 1000,
            read: true,
            title: "kept",
          },
        ],
      });
      const ids = () => useAgentStore.getState().notifications.map((n) => n.id);

      push();
      expect(ids()).toHaveLength(2);
      await bellSettled();
      await vi.waitFor(() =>
        expect(useAgentStore.getState().notificationsBarred).toBe(true),
      );
      expect([
        ids(),
        useAgentStore.getState().notificationChangesBarred,
        toastError.mock.calls.length,
      ]).toEqual([["x"], true, 0]);

      // A refused mark-read has no notice of its own to take out.
      useAgentStore.setState((s) => ({
        notifications: s.notifications.map((n) => ({ ...n, read: false })),
      }));
      useAgentStore.getState().markAllRead();
      await bellSettled();
      expect(ids()).toEqual(["x"]);
    } finally {
      g.__bell = answer;
    }
  });

  /** Only the newest read says what the bell shows, as with the list itself. */
  it("a refusal that comes back after a newer read went through leaves the bell allowed", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const g = globalThis as unknown as {
      __bell: (cmd: string, args: Record<string, unknown>) => unknown;
    };
    const plain = g.__bell;
    const held: { refuse: (() => void) | null } = { refuse: null };
    g.__bell = (cmd, args) => {
      if (cmd === "hylla_bell_list" && held.refuse === null) {
        return new Promise((_, no) => {
          held.refuse = () =>
            no(
              '"hylla_bell_list" is not declared in Settings > Pairing > What the phone may start',
            );
        });
      }
      return plain(cmd, args);
    };
    try {
      const older = useAgentStore.getState().loadNotifications();
      await vi.waitFor(() => expect(held.refuse).not.toBeNull());
      listed = [stored("z")];
      await useAgentStore.getState().loadNotifications();
      held.refuse?.();
      await older;
    } finally {
      g.__bell = plain;
    }
    expect(useAgentStore.getState().notificationsBarred).toBe(false);
    vi.restoreAllMocks();
  });

  it("starts allowed: nothing has refused this device yet", async () => {
    vi.resetModules();
    const fresh = await import("./agentStore");
    expect(fresh.useAgentStore.getState().notificationsBarred).toBe(false);
  });

  /** Only the computer's own refusal of a bell command is a list's no. */
  it("words that only mention a bell command, or name another, are still a fault on the computer", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    failing = "hylla_bell_list";
    for (const words of [
      'work.db: "hylla_bell_list" is not declared in a table',
      '"hylla_kanban_board" is not declared in Settings > Pairing > What the phone may start',
      '"hylla_bell_list"  is not declared',
    ]) {
      failure = () => words;
      await useAgentStore.getState().loadNotifications();
    }
    expect([
      toastError.mock.calls.length,
      useAgentStore.getState().notificationsBarred,
    ]).toEqual([3, false]);
    vi.restoreAllMocks();
  });

  it("a list the desktop refuses says so in plain words, and its reason goes to the log", async () => {
    const logged = vi.spyOn(console, "error").mockImplementation(() => {});
    failing = "hylla_bell_list";
    failure = () => "work.db could not be read: disk I/O error";
    await useAgentStore.getState().loadNotifications();
    expect(toastError).toHaveBeenCalledWith(
      "Your notifications could not be loaded.",
      { description: DESKTOP_FAILED },
    );
    expect(logged).toHaveBeenCalledWith(
      expect.stringContaining("could not be loaded"),
      "work.db could not be read: disk I/O error",
    );
    vi.restoreAllMocks();
  });

  it("a mark-read the link dropped under is kept, shown, and sent once more when the link is back", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    listed = [stored("x")];
    await useAgentStore.getState().loadNotifications();
    failing = "hylla_bell_read";
    failure = droppedUnder;
    useAgentStore.getState().markAllRead();
    await bellSettled();
    expect(toastError).not.toHaveBeenCalled();
    // A list read before the resend lands still says unread: what shows is
    // what the person did.
    failing = null;
    await useAgentStore.getState().loadNotifications();
    expect(useAgentStore.getState().notifications[0].read).toBe(true);

    setLinkStatus("live");
    await bellSettled();
    expect(of("hylla_bell_read").map((c) => c.args.ids)).toEqual([
      ["x"],
      ["x"],
    ]);
    // Sent once per link that comes back, never again once it landed.
    setLinkStatus("lost");
    setLinkStatus("live");
    await bellSettled();
    expect(of("hylla_bell_read")).toHaveLength(2);
    expect(toastError).not.toHaveBeenCalled();
  });

  it("a clear made while the link is away is kept out and sent when it is back", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    listed = [stored("x"), stored("y")];
    await useAgentStore.getState().loadNotifications();
    failing = "hylla_bell_clear";
    failure = () => new RemoteNotConnected("hylla_bell_clear");
    useAgentStore.getState().dismissNotification("x");
    await bellSettled();
    await useAgentStore.getState().loadNotifications();
    expect(useAgentStore.getState().notifications.map((n) => n.id)).toEqual([
      "y",
    ]);
    failing = null;
    setLinkStatus("live");
    await bellSettled();
    expect(of("hylla_bell_clear").map((c) => c.args.ids)).toEqual([
      ["x"],
      ["x"],
    ]);
    expect(toastError).not.toHaveBeenCalled();
  });

  it("a clear and a read held for the link outlive a relaunch, and are sent once it is live", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    listed = [stored("x"), stored("y"), stored("z")];
    await useAgentStore.getState().loadNotifications();
    failing = "hylla_bell_clear";
    failure = () => new RemoteNotConnected("hylla_bell_clear");
    useAgentStore.getState().dismissNotification("x");
    await bellSettled();
    failing = "hylla_bell_read";
    failure = droppedUnder;
    useAgentStore.getState().markAllRead();
    await bellSettled();
    failing = null;

    // iOS kills the app in the background: the modules load again from
    // nothing, as on a relaunch, and only what the phone kept survives.
    vi.resetModules();
    const relaunched = await import("./agentStore");
    const link = await import("@/lib/remote/linkStatus");
    const before = of("hylla_bell_clear").length;

    // A list read before the link is live still shows what the person did.
    await relaunched.useAgentStore.getState().loadNotifications();
    expect(
      relaunched.useAgentStore.getState().notifications.map((n) => n.id),
    ).toEqual(["y", "z"]);
    expect(
      relaunched.useAgentStore.getState().notifications.every((n) => n.read),
    ).toBe(true);

    link.setLinkStatus("live");
    await relaunched.bellSettled();
    expect(
      of("hylla_bell_clear")
        .slice(before)
        .map((c) => c.args.ids),
    ).toEqual([["x"]]);
    const reads = of("hylla_bell_read");
    expect(reads[reads.length - 1].args.ids).toEqual(["y", "z"]);
    expect(toastError).not.toHaveBeenCalled();

    // Landed: a later relaunch sends nothing again.
    const sent = calls.length;
    vi.resetModules();
    const again = await import("./agentStore");
    const link2 = await import("@/lib/remote/linkStatus");
    link2.setLinkStatus("lost");
    link2.setLinkStatus("live");
    await again.bellSettled();
    expect(calls.length).toBe(sent);

    // The killed run's own copy still holds them in memory; let it land them
    // here so the next spec starts with nothing held.
    setLinkStatus("live");
    await bellSettled();
  });

  it("a held change this phone cannot keep says so: a relaunch would lose it", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    vi.spyOn(console, "error").mockImplementation(() => {});
    vi.stubGlobal("localStorage", undefined);
    listed = [stored("x")];
    await useAgentStore.getState().loadNotifications();
    failing = "hylla_bell_clear";
    failure = () => new RemoteNotConnected("hylla_bell_clear");
    useAgentStore.getState().dismissNotification("x");
    await bellSettled();
    expect(toastError).toHaveBeenCalledWith(
      "A notification change is not saved on this device yet.",
      expect.objectContaining({
        description:
          "If Hylla closes before your computer is back, the change is lost.",
      }),
    );
    // Still sent once the link is back, as long as the app stays open.
    failing = null;
    setLinkStatus("live");
    await bellSettled();
    expect(of("hylla_bell_clear")).toHaveLength(2);
  });

  it("kept changes that cannot be read on relaunch are told, never dropped quietly", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    localStorage.setItem("hylla:bell-unsent", "{not json");
    vi.resetModules();
    const relaunched = await import("./agentStore");
    const link = await import("@/lib/remote/linkStatus");
    await vi.waitFor(() =>
      expect(toastError).toHaveBeenCalledWith(
        "A notification change you made was not saved.",
        { description: "Hylla closed before your computer was back." },
      ),
    );
    expect(localStorage.getItem("hylla:bell-unsent")).toBeNull();
    link.setLinkStatus("live");
    await relaunched.bellSettled();
    expect(calls).toEqual([]);
  });

  it("a notice that never left the phone is saved when the link is back", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    failing = "hylla_bell_add";
    failure = () => new RemoteNotConnected("hylla_bell_add");
    push();
    await bellSettled();
    expect(useAgentStore.getState().notifications).toHaveLength(1);
    failing = null;
    setLinkStatus("live");
    await bellSettled();
    expect(of("hylla_bell_add")).toHaveLength(2);
    expect(toastError).not.toHaveBeenCalled();
  });

  it("a notice the link dropped under is never sent twice, and the person is told it may be lost", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    vi.spyOn(console, "error").mockImplementation(() => {});
    failing = "hylla_bell_add";
    failure = droppedUnder;
    push();
    await bellSettled();
    failing = null;
    setLinkStatus("live");
    await bellSettled();
    // The desktop refuses a notice id it already keeps, so it is not resent.
    expect(of("hylla_bell_add")).toHaveLength(1);
    expect(toastError).toHaveBeenCalledTimes(1);
    const [title, opts] = toastError.mock.calls[0] as [
      string,
      { description: string },
    ];
    expect(title).toBe("A notification may not have been saved.");
    expect(opts.description).not.toMatch(/os error|Broken pipe|websocket/i);
  });

  it("a list that cannot be read says so and keeps what is shown", async () => {
    push();
    await bellSettled();
    failing = "hylla_bell_list";
    await useAgentStore.getState().loadNotifications();
    expect(useAgentStore.getState().notifications).toHaveLength(1);
    expect(toastError).toHaveBeenCalledWith(
      "Your notifications could not be loaded.",
      { description: DESKTOP_FAILED },
    );
  });
});
