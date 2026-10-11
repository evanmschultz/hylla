// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PhoneLinkFault } from "./PhoneLinkFault";

/** Unmounts, then lets each listener's unlisten reach the mock before it goes. */
async function unmountAll() {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
}

afterEach(unmountAll);

const FAULT =
  "Pairing is off: settings row `phone_link` cannot be read. Fix: save it again in Settings > Pairing.";

/** The desktop as the webview reaches it: `remote_link_fault` answers `now`. */
function desktop(now: unknown) {
  mockIPC(
    (cmd) => {
      if (cmd === "remote_link_fault") return now;
      throw new Error(`unanswered command: ${cmd}`);
    },
    { shouldMockEvents: true },
  );
}

/** The literal `src-tauri/src/lib.rs` emits, so a rename on either side fails here. */
async function announce(fault: string | null) {
  await act(async () => {
    await emit("hylla:remote-terminal-fault", fault);
  });
}

describe("PhoneLinkFault", () => {
  it("shows the launch's fault read on mount, opens settings, and clears when it clears", async () => {
    desktop(FAULT);
    const onOpenSettings = vi.fn();
    await act(async () => {
      render(<PhoneLinkFault onOpenSettings={onOpenSettings} />);
    });
    const announced = screen.getByRole("alert").textContent;
    const tone = screen
      .getByTestId("phone-link-fault")
      .getAttribute("data-tone");

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Pairing error" }));
    });
    const detail = screen.getByRole("dialog").textContent;
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Open settings" }));
    });
    await announce(null);

    expect({
      announced,
      tone,
      detail,
      opened: onOpenSettings.mock.calls.length,
      after: screen.queryByRole("alert"),
    }).toEqual({
      announced: FAULT,
      tone: "error",
      detail: `${FAULT}Open settings`,
      opened: 1,
      after: null,
    });
  });

  it("renders nothing while the link is fine, then a fault as it arrives", async () => {
    desktop(null);
    await act(async () => {
      render(<PhoneLinkFault onOpenSettings={() => {}} />);
    });
    const before = screen.queryByRole("alert");
    await announce(FAULT);

    expect({
      before,
      label: screen.getByRole("button", { name: "Pairing error" }) !== null,
      announced: screen.getByRole("alert").textContent,
    }).toEqual({ before: null, label: true, announced: FAULT });
  });

  // A host with no runtime behind the command answers nothing, and a refused
  // read is no fault the person can act on: both show nothing.
  it("shows no fault for an answer that is not one, or a refused read", async () => {
    desktop(undefined);
    const quiet = render(<PhoneLinkFault onOpenSettings={() => {}} />);
    await act(async () => {});
    const nothing = quiet.container.innerHTML;
    await unmountAll();
    mockIPC(
      (cmd) => {
        throw `${cmd}: not allowed`;
      },
      { shouldMockEvents: true },
    );
    const refused = render(<PhoneLinkFault onOpenSettings={() => {}} />);
    await act(async () => {});

    expect([nothing, refused.container.innerHTML]).toEqual(["", ""]);
  });
});
