// @vitest-environment jsdom

import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

// The desktop answers at the true boundary, Tauri's own IPC mock, and its
// events travel the same way. Its terminal service already lists the terminal
// a phone just opened, as it does by the time the opened word goes out.
await import("@tauri-apps/api/mocks").then((mocks) => {
  mocks.mockWindows("main");
  mocks.mockIPC(
    (cmd) =>
      cmd === "pty_sessions"
        ? [
            {
              id: 14,
              shellPid: 1400,
              name: null,
              command: "zsh",
              folder: "/Users/evan/workspace",
              startedMs: 1,
              outputMs: null,
              ended: null,
              service: "s",
              computer: "c",
            },
          ]
        : null,
    { shouldMockEvents: true },
  );
});

const { emit } = await import("@tauri-apps/api/event");
const { hearOpenedElsewhere, OPENED_EVENT } = await import(
  "@/modules/terminal/lib/openedElsewhere"
);
const { terminalName } = await import("@/modules/terminal/lib/terminalNames");
const { useTerminalsOpenedElsewhere } = await import("./useTerminalsElsewhere");

afterEach(cleanup);

/**
 * DL-685 item 3: a terminal's name never changes. A tab a phone opens on the
 * desktop is named from its first paint as it is named for good, never by a
 * number first and its folder and program a frame later.
 */
describe("a tab for a terminal a phone opened", () => {
  it("is given its real name when it is made", async () => {
    await hearOpenedElsewhere();
    const named: string[] = [];
    renderHook(() =>
      useTerminalsOpenedElsewhere(
        true,
        (pty) => named.push(terminalName(pty)),
        {
          current: [],
        },
      ),
    );

    await emit(OPENED_EVENT, { id: 14, shellPid: 1400 });

    await waitFor(() => expect(named).toEqual(["workspace · zsh 14"]));
  });
});
