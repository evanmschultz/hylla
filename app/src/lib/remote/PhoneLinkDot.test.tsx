// @vitest-environment jsdom

import { emit } from "@tauri-apps/api/event";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { PhoneLinkDot } from "./PhoneLinkDot";
import type { LiveConnection } from "./phoneLink";

/** Unmounts, then lets each listener's unlisten reach the mock before it goes. */
async function unmountAll() {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
}

afterEach(unmountAll);

const IPHONE: LiveConnection = {
  connection: 3,
  deviceId: "0b".repeat(16),
  label: "iphone",
};

/**
 * The desktop's `remote_*` commands as the webview reaches them over IPC, and
 * its broadcasts as events under the literal names `src-tauri/src/lib.rs`
 * emits. A hold that lands is broadcast to every window, as `remote_set_paused`
 * does, so two dots on one desktop hear one event.
 */
function desktop(
  live: unknown = [],
  answers: { paused?: unknown; refuse?: string } = {},
) {
  let held: unknown = answers.paused ?? false;
  mockIPC(
    async (cmd, args) => {
      switch (cmd) {
        case "remote_connections":
          return live;
        case "remote_paused":
          return held;
        case "remote_set_paused": {
          if (answers.refuse !== undefined) throw answers.refuse;
          held = (args as { paused: boolean }).paused;
          await emit("hylla:remote-paused", held);
          return held;
        }
      }
      throw new Error(`unanswered command: ${cmd}`);
    },
    { shouldMockEvents: true },
  );
  return {
    held: () => held,
    connect: async (now: LiveConnection[]) => {
      await act(async () => {
        await emit("hylla:remote-connections", now);
      });
    },
  };
}

async function click(name: string) {
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name }));
  });
}

describe("the desktop's phone-link indicator", () => {
  // The mic-dot rule: present while something is happening, absent otherwise.
  it("stays out of the way until a phone is on the link", async () => {
    const link = desktop();
    await act(async () => {
      render(<PhoneLinkDot />);
    });
    const quiet = screen.queryByTestId("phone-link");

    await link.connect([IPHONE]);

    expect([quiet, screen.getByTestId("phone-link").textContent]).toEqual([
      null,
      "iphone connected",
    ]);
  });

  it("holds every phone off from the dot and lets them back from the same place", async () => {
    const link = desktop([IPHONE]);
    await act(async () => {
      render(<PhoneLinkDot />);
    });

    await click("iphone connected");
    await click("Pause");
    const paused = [link.held(), screen.getByTestId("phone-link").textContent];

    // Pausing cut the connection, so the desktop hears an empty list; the
    // indicator must stay, or nothing offers Resume.
    await link.connect([]);
    const still = screen.getByTestId("phone-link").textContent;
    await click("Devices paused");
    await click("Resume");

    expect([paused, still, link.held()]).toEqual([
      [true, "Devices paused"],
      "Devices paused",
      false,
    ]);
  });

  it("shows a refused hold rather than reporting one that never landed", async () => {
    const link = desktop([IPHONE], {
      refuse: "Pairing is off, so there are no phones to hold off",
    });
    await act(async () => {
      render(<PhoneLinkDot />);
    });

    await click("iphone connected");
    await click("Pause");
    await click("iphone connected");

    expect([
      screen.getByRole("dialog").textContent,
      link.held(),
      screen.queryByRole("button", { name: "Devices paused" }),
    ]).toEqual([expect.stringContaining("no phones to hold off"), false, null]);
  });

  // Two dots on one desktop: the status bar's and the pairing panel's. A dot
  // that read `paused` once at mount shows the opposite of the truth for as
  // long as it stays mounted, and a privacy indicator that lies is worse than
  // no indicator.
  it("follows a pause pressed on another surface", async () => {
    desktop([IPHONE]);
    let bar!: ReturnType<typeof render>;
    let panel!: ReturnType<typeof render>;
    await act(async () => {
      bar = render(<PhoneLinkDot />);
      panel = render(<PhoneLinkDot always />);
    });

    await act(async () => {
      fireEvent.click(
        within(bar.container).getByRole("button", { name: "iphone connected" }),
      );
    });
    await act(async () => {
      fireEvent.click(
        within(bar.container).getByRole("button", { name: "Pause" }),
      );
    });

    expect([
      within(bar.container).getByTestId("phone-link").textContent,
      within(panel.container).getByTestId("phone-link").textContent,
    ]).toEqual(["Devices paused", "Devices paused"]);
  });

  // A hold another window pressed reaches this one only as the event.
  it("shows a hold it hears from the desktop and one it reads on mount", async () => {
    desktop([], { paused: true });
    await act(async () => {
      render(<PhoneLinkDot />);
    });
    const read = screen.getByTestId("phone-link").textContent;
    await act(async () => {
      await emit("hylla:remote-paused", false);
    });

    expect([read, screen.queryByTestId("phone-link")]).toEqual([
      "Devices paused",
      null,
    ]);
  });

  // Pause is process state, not a stored policy. Saying so where it is
  // pressed is the whole mitigation, so it is locked here.
  it("says a pause lasts only until the desktop app restarts", async () => {
    desktop([IPHONE]);
    await act(async () => {
      render(<PhoneLinkDot />);
    });

    await click("iphone connected");
    await click("Pause");
    await click("Devices paused");

    expect(screen.getByRole("dialog").textContent).toContain(
      "No device can reach this computer until you resume, or until Hylla restarts.",
    );
  });

  // A browser tab, or any host with no Tauri runtime behind the command, answers
  // nothing. Nothing on the link is the truth, so the shell must still paint.
  it("shows no dot where the host answers nothing", async () => {
    desktop(null, { paused: null });

    await act(async () => {
      render(
        <div data-testid="shell">
          <PhoneLinkDot />
        </div>,
      );
    });

    expect([
      screen.getByTestId("shell").isConnected,
      screen.queryByTestId("phone-link"),
    ]).toEqual([true, null]);
  });

  // Green over a link that is off, broken or empty says the opposite of the
  // truth: it means a phone is on the link.
  it("is green only while a phone is on a link that listens", async () => {
    const seen = async (
      pairing: "on" | "off" | "failed",
      live: LiveConnection[] = [],
    ) => {
      desktop(live);
      const view = render(<PhoneLinkDot always pairing={pairing} />);
      await act(async () => {});
      const button = within(view.container).getByRole("button");
      const shown = {
        name: button.getAttribute("aria-label"),
        tone: within(view.container)
          .getByTestId("link-dot")
          .getAttribute("data-tone"),
      };
      await unmountAll();
      return shown;
    };

    expect({
      off: await seen("off"),
      failed: await seen("failed"),
      on: await seen("on"),
      phone: await seen("on", [IPHONE]),
    }).toEqual({
      off: { name: "Pairing off", tone: "off" },
      failed: { name: "Pairing error", tone: "fault" },
      on: { name: "Waiting for your device", tone: "off" },
      phone: { name: `${IPHONE.label} connected`, tone: "live" },
    });
  });

  it("revokes the one connected phone from the dot when the host offers it", async () => {
    desktop([IPHONE]);
    const revoked: string[] = [];
    await act(async () => {
      render(<PhoneLinkDot onRevoke={(id) => revoked.push(id)} />);
    });

    await click("iphone connected");
    await click("Revoke");

    expect(revoked).toEqual([IPHONE.deviceId]);
  });
});
