// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import path from "node:path";
import {
  answerBoardRead,
  NOT_A_BOARD_READ,
} from "@/lib/boardSync.test-support";
import type { KanbanBoard, KanbanFreeCard } from "@/lib/hylla";
import { FakeDesktop } from "@/lib/remote/fakeDesktop.test-support";
import { clearMocks } from "@tauri-apps/api/mocks";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
// Transformed while collecting, where no test timeout runs.
import "./MobileApp";
import {
  mockPhoneShell,
  PHONE_STORE,
  stubBrowserGaps,
} from "./phoneShell.test-support";

/*
 * The real phone App over a fake desktop: a board change for a card nobody
 * is looking at must leave a mirrored terminal alone. The link stays the one
 * link, the terminal is attached once, its view is the same element, and its
 * cover never says it is not live.
 */

const PINNED = { host: "192.168.1.20:4953", fingerprint: "ab12-cd34-ef56" };

class NoWebSocket {
  constructor() {
    throw new Error("the phone opened a browser WebSocket");
  }
}

let desktop: FakeDesktop;

/** The declarations the phone shell seeds into an empty store at launch. */
function shippedPhoneStore(): Record<string, unknown> {
  return JSON.parse(
    readFileSync(
      path.resolve(
        __dirname,
        "../../../mobile/src-tauri/defaults/phone-link.json",
      ),
      "utf8",
    ),
  );
}

/** A board of one card, as the desktop's light list carries it. */
function boardOf(title: string, touched: number): KanbanBoard {
  const card: KanbanFreeCard = {
    id: "hylla.work@main/card/k",
    title,
    column: "todo",
    branch: null,
    body: "",
    attachments: [],
    version: `v${touched}`,
    author: "orchestrator",
    created_seq: 1,
    topped_seq: 1,
    updated_seq: touched,
    touched_seq: touched,
    comments: [],
    questions: [],
    outcomes: [],
    thread_held: false,
  };
  return {
    columns: [{ name: "todo", position: 0 }],
    runs: [],
    cards: [],
    free_cards: [card],
  } as KanbanBoard;
}

/** Every terminal the phone attached, oldest first. */
function attached(): unknown[] {
  return desktop.calls
    .filter((c) => c.cmd === "remote_pty_attach")
    .map((c) => (c as { args: { id?: unknown } }).args.id);
}

const asked = (cmd: string) => desktop.asked.filter((c) => c === cmd).length;

beforeEach(() => {
  vi.stubGlobal("WebSocket", NoWebSocket);
  desktop = new FakeDesktop();
  desktop.sessions = [{ id: 5, cols: 80, rows: 24, shell_pid: 200 }];
  stubBrowserGaps();
  vi.stubEnv("MODE", "mobile");
});

afterEach(async () => {
  cleanup();
  // Unmounting App releases listeners asynchronously; they must reach the
  // mocked runtime before it is removed.
  await new Promise((r) => setTimeout(r, 50));
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  clearMocks();
  vi.resetModules();
});

describe("a board change on the phone", () => {
  it("leaves a mirrored terminal attached once, mounted once and live", async () => {
    let mark = 1;
    let board = boardOf("First", 1);
    desktop.board = (cmd, args) => {
      if (cmd === "hylla_kanban_board_mark") return { mark: String(mark) };
      const answer = answerBoardRead(cmd, args, board);
      return answer === NOT_A_BOARD_READ ? undefined : answer;
    };
    desktop.link.paired = PINNED;
    mockPhoneShell({
      files: { [PHONE_STORE]: shippedPhoneStore() },
      answer: (cmd, args) =>
        cmd === "push_device_token"
          ? Promise.reject({ kind: "unsupported", message: "not an iPhone" })
          : desktop.link.handle(cmd, args),
      platformAnswersNull: true,
      events: true,
    });
    vi.resetModules();
    const { MobileApp } = await import("./MobileApp");
    render(<MobileApp />);
    await screen.findByRole(
      "navigation",
      { name: "Main" },
      { timeout: 60_000 },
    );
    await waitFor(() => expect(attached()).toEqual([5]), { timeout: 20_000 });
    // The modules the App loaded, not this file's: the boot reset them.
    const { markLeafScreen } = await import(
      "@/modules/terminal/lib/leafScreen"
    );
    const { linkStatus } = await import("@/lib/remote/linkStatus");

    const leaf = await waitFor(() => {
      const el = document.querySelector<HTMLElement>(
        "[data-pane-leaf][data-pane-remote]",
      );
      if (el === null) throw new Error("no mirrored pane yet");
      return el;
    });
    // The grid drew the desktop's screen: from here a cover would say it is
    // the last screen, which is what a re-attach on a live link looks like.
    act(() => markLeafScreen(Number(leaf.getAttribute("data-pane-leaf"))));
    await waitFor(() =>
      expect(screen.queryByTestId("mirror-not-live")).toBe(null),
    );
    await waitFor(() =>
      expect(asked("hylla_kanban_board_since")).toBeGreaterThan(0),
    );

    let coverShown = false;
    const watch = new MutationObserver(() => {
      if (document.querySelector('[data-testid="mirror-not-live"]') !== null)
        coverShown = true;
    });
    watch.observe(document.body, {
      subtree: true,
      childList: true,
      attributes: true,
    });
    const reads = asked("hylla_kanban_board_since");

    board = boardOf("Second", 2);
    mark = 2;
    await waitFor(
      () => expect(asked("hylla_kanban_board_since")).toBeGreaterThan(reads),
      { timeout: 10_000 },
    );
    // Past the moment a stream may be away before its cover shows.
    await new Promise((r) => setTimeout(r, 1_500));
    watch.disconnect();

    expect(attached()).toEqual([5]);
    expect(desktop.link.opened).toEqual(["/rpc"]);
    expect(linkStatus()).toBe("live");
    expect(
      document.querySelector("[data-pane-leaf][data-pane-remote]"),
      "the terminal's view was mounted again",
    ).toBe(leaf);
    expect(leaf.isConnected).toBe(true);
    expect(coverShown, "the terminal's cover said it was not live").toBe(false);
  }, 90_000);
});
