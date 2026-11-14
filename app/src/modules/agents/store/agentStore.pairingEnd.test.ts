// @vitest-environment jsdom

/**
 * The bell's changes waiting for the link name the paired computer's notices,
 * titles included, so they go with the pairing (the developer's sign-out
 * ruling): none stays in this device's storage, none is sent later, and a
 * write still on its way as the pairing ends puts nothing back.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type Call = { cmd: string; args: Record<string, unknown> };
const calls: Call[] = [];
/** Each call to `held` waits here until the test lets it go. */
let holding: string | null = null;
let letGo: (() => void) | null = null;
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

(globalThis as Record<string, unknown>).__bell = async (
  cmd: string,
  args: Record<string, unknown>,
) => {
  calls.push({ cmd, args });
  if (cmd === holding) {
    holding = null;
    await new Promise<void>((r) => {
      letGo = r;
    });
  }
  if (cmd === failing) throw new RemoteNotConnected(cmd);
  switch (cmd) {
    case "hylla_bell_list":
      return [];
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
import { onPairingEndLeft } from "@/lib/pairingEndLeft";
import { endPairing, setLinkStatus } from "@/lib/remote/linkStatus";
import { RemoteNotConnected } from "@/mobile/ipc/routes";
import { bellSettled, useAgentStore } from "./agentStore";

const KEPT_KEY = "hylla:bell-unsent";
/** Every notice title below carries this, so one scan finds any of them. */
const MARK = "BOARD-TEXT-";

const of = (cmd: string) => calls.filter((c) => c.cmd === cmd);

function push(title: string): void {
  useAgentStore.getState().pushNotification({
    source: "terminal",
    agent: "claude",
    kind: "finished",
    tabId: 3,
    leafId: 7,
    session: 41,
    title,
  } as Parameters<
    ReturnType<typeof useAgentStore.getState>["pushNotification"]
  >[0]);
}

/** Every key of this device's storage that holds the old computer's text. */
function leftOnDevice(): string[] {
  const found: string[] = [];
  for (let i = 0; i < localStorage.length; i++) {
    const key = localStorage.key(i) ?? "";
    if (`${key}=${localStorage.getItem(key)}`.includes(MARK)) found.push(key);
  }
  return found;
}

beforeEach(() => {
  calls.length = 0;
  holding = null;
  letGo = null;
  failing = null;
  toastError.mockClear();
  stubDraftStorage();
  vi.spyOn(console, "warn").mockImplementation(() => {});
  useAgentStore.setState({ notifications: [] });
  setLinkStatus("lost");
});

afterEach(async () => {
  letGo?.();
  failing = null;
  await bellSettled();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("a pairing's end leaves none of the bell's changes on the phone", () => {
  it("deletes the changes kept for the link, and sends none of them to the next pairing", async () => {
    failing = "hylla_bell_add";
    push(`${MARK}held`);
    await bellSettled();
    expect(leftOnDevice()).toEqual([KEPT_KEY]);

    endPairing();
    failing = null;
    setLinkStatus("live");
    await bellSettled();

    expect([
      leftOnDevice(),
      localStorage.getItem(KEPT_KEY),
      of("hylla_bell_add").length,
      useAgentStore.getState().notifications,
    ]).toEqual([[], null, 1, []]);
  });

  it("a write on its way as the pairing ends keeps nothing when its link fails", async () => {
    holding = "hylla_bell_add";
    failing = "hylla_bell_add";
    push(`${MARK}on-its-way`);
    await vi.waitFor(() => expect(letGo).not.toBeNull());

    endPairing();
    letGo?.();
    await bellSettled();
    setLinkStatus("live");
    await bellSettled();

    expect([leftOnDevice(), of("hylla_bell_add").length]).toEqual([[], 1]);
  });

  it("a write queued behind one on its way is never sent once the pairing ends", async () => {
    holding = "hylla_bell_add";
    push(`${MARK}first`);
    await vi.waitFor(() => expect(letGo).not.toBeNull());
    push(`${MARK}second`);

    endPairing();
    letGo?.();
    await bellSettled();

    expect([leftOnDevice(), of("hylla_bell_add").length]).toEqual([[], 1]);
  });

  // A sign-out lands on the pair screen, where no toast draws.
  it("says what stays to the screen a sign-out lands on, and that nothing does once it goes", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const heard: (string | null)[] = [];
    const stop = onPairingEndLeft((kind, why) => {
      if (kind === "bell") heard.push(why);
    });
    const remove = localStorage.removeItem.bind(localStorage);
    vi.spyOn(localStorage, "removeItem").mockImplementation((name) => {
      if (name === KEPT_KEY) throw new Error("the disk is locked");
      remove(name);
    });
    endPairing();
    vi.restoreAllMocks();
    endPairing();
    stop();

    expect([heard, toastError.mock.calls]).toEqual([
      ["They stay on this device. the disk is locked", null],
      [],
    ]);
  });

  it("keeps what changes under the next pairing", async () => {
    endPairing();
    failing = "hylla_bell_add";
    push("under the new pairing");
    await bellSettled();
    expect(localStorage.getItem(KEPT_KEY)).toContain("under the new pairing");
    failing = null;
    setLinkStatus("live");
    await bellSettled();
    expect(localStorage.getItem(KEPT_KEY)).toBeNull();
  });
});
