// @vitest-environment jsdom

import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PhoneLinkDot } from "./PhoneLinkDot";
import type { LiveConnection, PhoneLinkClient } from "./phoneLink";

afterEach(cleanup);

const IPHONE: LiveConnection = {
  connection: 3,
  deviceId: "0b".repeat(16),
  label: "iphone",
};

function client(live: LiveConnection[] = []): PhoneLinkClient & {
  push: (live: LiveConnection[]) => void;
  held: () => boolean;
  refuse: (why: string | null) => void;
} {
  let present: (live: LiveConnection[]) => void = () => {};
  let held = false;
  let refusal: string | null = null;
  // One broadcast for every mounted dot, as the desktop's own event is.
  const holders = new Set<(paused: boolean) => void>();
  return {
    connections: vi.fn(async () => live),
    onConnections: vi.fn(async (next: (live: LiveConnection[]) => void) => {
      present = next;
      return () => {};
    }),
    paused: vi.fn(async () => held),
    onPaused: vi.fn(async (next: (paused: boolean) => void) => {
      holders.add(next);
      return () => holders.delete(next);
    }),
    setPaused: vi.fn(async (next: boolean) => {
      if (refusal !== null) throw new Error(refusal);
      held = next;
      for (const fn of holders) fn(held);
      return held;
    }),
    push: (next) => present(next),
    held: () => held,
    refuse: (why) => {
      refusal = why;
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
    const fake = client();
    await act(async () => {
      render(<PhoneLinkDot client={fake} />);
    });
    const quiet = screen.queryByTestId("phone-link");

    await act(async () => {
      fake.push([IPHONE]);
    });

    expect([quiet, screen.getByTestId("phone-link").textContent]).toEqual([
      null,
      "iphone connected",
    ]);
  });

  it("holds every phone off from the dot and lets them back from the same place", async () => {
    const fake = client([IPHONE]);
    await act(async () => {
      render(<PhoneLinkDot client={fake} />);
    });

    await click("iphone connected");
    await click("Pause");
    const paused = [fake.held(), screen.getByTestId("phone-link").textContent];

    // Pausing cut the connection, so the desktop hears an empty list; the
    // indicator must stay, or nothing offers Resume.
    await act(async () => {
      fake.push([]);
    });
    const still = screen.getByTestId("phone-link").textContent;
    await click("Phones paused");
    await click("Resume");

    expect([paused, still, fake.held()]).toEqual([
      [true, "Phones paused"],
      "Phones paused",
      false,
    ]);
  });

  it("shows a refused hold rather than reporting one that never landed", async () => {
    const fake = client([IPHONE]);
    fake.refuse("Pairing is off, so there are no phones to hold off");
    await act(async () => {
      render(<PhoneLinkDot client={fake} />);
    });

    await click("iphone connected");
    await click("Pause");
    await click("iphone connected");

    expect([
      screen.getByRole("dialog").textContent,
      fake.held(),
      screen.queryByRole("button", { name: "Phones paused" }),
    ]).toEqual([expect.stringContaining("no phones to hold off"), false, null]);
  });

  // Two dots on one desktop: the status bar's and the pairing panel's. A dot
  // that read `paused` once at mount shows the opposite of the truth for as
  // long as it stays mounted, and a privacy indicator that lies is worse than
  // no indicator.
  it("follows a pause pressed on another surface", async () => {
    const fake = client([IPHONE]);
    let bar!: ReturnType<typeof render>;
    let panel!: ReturnType<typeof render>;
    await act(async () => {
      bar = render(<PhoneLinkDot client={fake} />);
      panel = render(<PhoneLinkDot client={fake} always />);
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
    ]).toEqual(["Phones paused", "Phones paused"]);
  });

  // Pause is process state, not a stored policy. Saying so where it is
  // pressed is the whole mitigation, so it is locked here.
  it("says a pause lasts only until the desktop app restarts", async () => {
    const fake = client([IPHONE]);
    await act(async () => {
      render(<PhoneLinkDot client={fake} />);
    });

    await click("iphone connected");
    await click("Pause");
    await click("Phones paused");

    expect(screen.getByRole("dialog").textContent).toContain(
      "until Hylla restarts",
    );
  });

  // A browser tab, or any host with no Tauri runtime behind the command, answers
  // nothing. Nothing on the link is the truth, so the shell must still paint.
  it("shows no dot where the host answers nothing", async () => {
    const fake = client();
    fake.connections = vi.fn(async () => null as unknown as LiveConnection[]);
    fake.paused = vi.fn(async () => null as unknown as boolean);

    await act(async () => {
      render(
        <div data-testid="shell">
          <PhoneLinkDot client={fake} />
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
      const view = render(
        <PhoneLinkDot client={client(live)} always pairing={pairing} />,
      );
      await act(async () => {});
      const button = within(view.container).getByRole("button");
      const shown = {
        name: button.getAttribute("aria-label"),
        tone: within(view.container)
          .getByTestId("link-dot")
          .getAttribute("data-tone"),
      };
      view.unmount();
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
      on: { name: "Waiting for your phone", tone: "off" },
      phone: { name: `${IPHONE.label} connected`, tone: "live" },
    });
  });

  it("revokes the one connected phone from the dot when the host offers it", async () => {
    const fake = client([IPHONE]);
    const revoked: string[] = [];
    await act(async () => {
      render(
        <PhoneLinkDot client={fake} onRevoke={(id) => revoked.push(id)} />,
      );
    });

    await click("iphone connected");
    await click("Revoke");

    expect(revoked).toEqual([IPHONE.deviceId]);
  });
});
