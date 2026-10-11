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
  if (cmd === failing) throw new Error(`${cmd} is down`);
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

import { PAGE_ORIGIN } from "../lib/bellApi";
import { bellSettled, useAgentStore } from "./agentStore";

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
  toastError.mockClear();
  useAgentStore.setState({ notifications: [] });
});

afterEach(async () => {
  await bellSettled();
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
      { description: "hylla_bell_clear is down" },
    );
  });

  it("a list that cannot be read says so and keeps what is shown", async () => {
    push();
    await bellSettled();
    failing = "hylla_bell_list";
    await useAgentStore.getState().loadNotifications();
    expect(useAgentStore.getState().notifications).toHaveLength(1);
    expect(toastError).toHaveBeenCalledWith(
      "Your notifications could not be loaded.",
      { description: "hylla_bell_list is down" },
    );
  });
});
