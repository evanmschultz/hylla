// @vitest-environment jsdom

import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PhoneWaiting } from "./PhoneWaiting";

afterEach(async () => {
  cleanup();
  // Each listener's unlisten reaches the mock before it goes.
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

/** One phone waiting, as `PairRequest` in `src-tauri/src/modules/remote/requests.rs` serializes it. */
function request(n: number) {
  return {
    id: `req-${n}`,
    label: `phone ${n}`,
    fingerprint: `fp-${n}`,
    code: `${n}${n}${n}-${n}${n}${n}`,
  };
}

/** The desktop as the webview reaches it: `remote_pair_requests` answers
 * `waiting`, and the event is the desktop's own broadcast. */
function desktop(waiting: unknown) {
  mockIPC(
    (cmd) => {
      if (cmd === "remote_pair_requests") return waiting;
      throw new Error(`unanswered command: ${cmd}`);
    },
    { shouldMockEvents: true },
  );
}

/** The literal `src-tauri/src/lib.rs` emits, so a rename on either side fails here. */
async function broadcast(waiting: unknown) {
  await act(async () => {
    await emit("hylla:remote-pair-requests", waiting);
  });
}

describe("PhoneWaiting", () => {
  it("is absent until a phone waits, names it, opens Pairing, and leaves when it is answered", async () => {
    desktop([]);
    const onOpen = vi.fn();
    await act(async () => {
      render(<PhoneWaiting onOpen={onOpen} />);
    });
    const before = screen.queryByTestId("phone-waiting");

    await broadcast([request(1)]);
    const one = screen.getByTestId("phone-waiting").textContent;
    await broadcast([request(1), request(2)]);
    const two = screen.getByRole("status").textContent;
    fireEvent.click(screen.getByTestId("phone-waiting"));
    await broadcast([]);

    expect({
      before,
      one,
      two,
      opened: onOpen.mock.calls.length,
      after: screen.queryByTestId("phone-waiting"),
    }).toEqual({
      before: null,
      one: "Device waiting — open Pairing",
      two: "2 devices waiting — open Pairing",
      opened: 1,
      after: null,
    });
  });

  it("reads a phone already waiting when it mounts", async () => {
    desktop([request(1)]);
    await act(async () => {
      render(<PhoneWaiting onOpen={() => {}} />);
    });

    expect(screen.getByRole("status").textContent).toBe(
      "Device waiting — open Pairing",
    );
  });

  // A host with no runtime behind the command answers nothing; that is no
  // phone waiting, on the read and on the event alike.
  it("counts an answer that is not a list as none waiting", async () => {
    desktop(null);
    await act(async () => {
      render(<PhoneWaiting onOpen={() => {}} />);
    });
    const read = screen.queryByTestId("phone-waiting");
    await broadcast([request(1)]);
    const heard = screen.getByRole("status").textContent;
    await broadcast({ waiting: 3 });

    expect({
      read,
      heard,
      after: screen.queryByTestId("phone-waiting"),
    }).toEqual({
      read: null,
      heard: "Device waiting — open Pairing",
      after: null,
    });
  });

  it("a first read that lands after a newer event never overwrites it", async () => {
    let answer: (waiting: unknown) => void = () => {};
    mockIPC(
      (cmd) => {
        if (cmd !== "remote_pair_requests") {
          throw new Error(`unanswered command: ${cmd}`);
        }
        return new Promise((resolve) => {
          answer = resolve;
        });
      },
      { shouldMockEvents: true },
    );
    await act(async () => {
      render(<PhoneWaiting onOpen={() => {}} />);
    });

    await broadcast([request(1), request(2)]);
    await act(async () => answer([]));

    expect(screen.queryByRole("status")?.textContent).toBe(
      "2 devices waiting — open Pairing",
    );
  });

  it("says it cannot check when the read is refused, and clears on the next event", async () => {
    mockIPC(
      (cmd) => {
        throw `${cmd}: not allowed`;
      },
      { shouldMockEvents: true },
    );
    const onOpen = vi.fn();
    await act(async () => {
      render(<PhoneWaiting onOpen={onOpen} />);
    });
    const shown = screen.getByTestId("phone-waiting-error");
    const refused = {
      alert: screen.getByRole("alert").textContent,
      why: shown.getAttribute("title"),
      tone: shown.getAttribute("data-tone"),
    };
    fireEvent.click(shown);
    await broadcast([request(1)]);

    expect({
      refused,
      opened: onOpen.mock.calls.length,
      after: screen.queryByRole("status")?.textContent,
      gone: screen.queryByTestId("phone-waiting-error"),
    }).toEqual({
      refused: {
        alert: "Can't check for waiting devices",
        why: "remote_pair_requests: not allowed",
        tone: "error",
      },
      opened: 1,
      after: "Device waiting — open Pairing",
      gone: null,
    });
  });

  // Without event mocking the event plugin's own command reaches the handler,
  // so a refused `listen` is refused where Tauri refuses it.
  it("says it cannot check when it cannot listen for changes", async () => {
    mockIPC((cmd) => {
      if (cmd === "remote_pair_requests") return [];
      if (cmd === "plugin:event|listen") {
        throw new Error("event.listen not allowed");
      }
      throw new Error(`unanswered command: ${cmd}`);
    });
    await act(async () => {
      render(<PhoneWaiting onOpen={() => {}} />);
    });

    expect(
      screen.getByTestId("phone-waiting-error").getAttribute("title"),
    ).toBe("event.listen not allowed");
  });
});
