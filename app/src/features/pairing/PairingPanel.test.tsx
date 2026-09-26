// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type AutoRevoked,
  type FaultListener,
  type LiveConnection,
  type PairedDevice,
  type PairingClient,
  PairingPanel,
  type PairingView,
} from "./PairingPanel";
import type { PhoneLinkSettingsClient } from "./PhoneLinkSettings";

afterEach(cleanup);

const LINK = `http://192.168.1.20:4960/#v=2&k=${"cd".repeat(32)}&t=${"ab".repeat(32)}`;
const DESKTOP_FP = "aaaa:bbbb:cccc:dddd:eeee:ffff:0000:1111";
const QR_SVG =
  '<?xml version="1.0" standalone="yes"?><svg xmlns="http://www.w3.org/2000/svg" width="29" height="29"><path d="M4 4h7v7H4z"/></svg>';

const IPAD: PairedDevice = {
  id: "0a".repeat(16),
  label: "ipad",
  enrolledAt: 1_800_000_000,
  expiresAt: 1_802_592_000,
  fingerprint: "1111:2222:3333:4444:5555:6666:7777:8888",
};

const IPHONE: PairedDevice = {
  id: "0b".repeat(16),
  label: "iphone",
  enrolledAt: 1_800_000_100,
  expiresAt: 1_802_592_100,
  fingerprint: "9999:aaaa:bbbb:cccc:dddd:eeee:ffff:0000",
};

function on(
  devices: PairedDevice[] = [IPAD, IPHONE],
  autoRevoked: AutoRevoked[] = [],
): PairingView {
  return {
    state: "on",
    link: LINK,
    qrSvg: QR_SVG,
    expiresAtUnix: 1_900_000_000,
    fingerprint: DESKTOP_FP,
    devices,
    autoRevoked,
  };
}

const OFF: PairingView = { state: "off" };

const LISTENING_ROW = {
  enabled: true,
  listen: "127.0.0.1:4960",
  commands: [],
  tuning: {},
};

/** Pairing on and listening, and never saving: these tests are about pairing. */
const QUIET_SETTINGS: PhoneLinkSettingsClient = {
  settings: async () => ({
    settings: LISTENING_ROW,
    unreadable: null,
    listening: true,
    stopped: false,
    problem: null,
    shipped: { ...LISTENING_ROW, enabled: false, listen: null },
    fullAppCommands: [],
    suggestedPort: 4960,
    alwaysAllowed: [],
  }),
  saveSettings: () => new Promise(() => {}),
  addresses: () => new Promise(() => {}),
};

function client(
  view: PairingView = on(),
  live: LiveConnection[] = [],
): PairingClient & {
  push: FaultListener;
  pushConnections: (live: LiveConnection[]) => void;
  held: () => boolean;
} {
  let listener: FaultListener = () => {};
  // The panel's list and its header dot both subscribe, as they do live.
  const present = new Set<(live: LiveConnection[]) => void>();
  let held = false;
  const holders = new Set<(paused: boolean) => void>();
  return {
    paused: vi.fn(async () => held),
    onPaused: vi.fn(async (next: (paused: boolean) => void) => {
      holders.add(next);
      return () => holders.delete(next);
    }),
    setPaused: vi.fn(async (next: boolean) => {
      held = next;
      for (const fn of holders) fn(held);
      return held;
    }),
    held: () => held,
    show: vi.fn(async () => view),
    revokeDevice: vi.fn(async () => view),
    rotate: vi.fn(async () => view),
    onFault: vi.fn(async (next: FaultListener) => {
      listener = next;
      return () => {};
    }),
    connections: vi.fn(async () => live),
    onConnections: vi.fn(async (next: (live: LiveConnection[]) => void) => {
      present.add(next);
      return () => present.delete(next);
    }),
    push: (fault) => listener(fault),
    pushConnections: (next) => {
      for (const fn of present) fn(next);
    },
  };
}

function connected(): (string | null)[] {
  return screen
    .queryAllByTestId("pairing-device")
    .map(
      (row) =>
        row.querySelector("[data-testid=pairing-device-live]")?.textContent ??
        null,
    );
}

function listed(): { label: string | null; fingerprint: string | null }[] {
  return screen.queryAllByTestId("pairing-device").map((row) => ({
    label:
      row.querySelector("[data-testid=pairing-device-label]")?.textContent ??
      null,
    fingerprint:
      row.querySelector("[data-testid=pairing-device-fingerprint]")
        ?.textContent ?? null,
  }));
}

async function click(name: string) {
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name }));
  });
}

describe("PairingPanel", () => {
  it("marks which paired phones are on the link, and follows them live", async () => {
    const fake = client(on(), [
      { connection: 3, deviceId: IPHONE.id, label: "iphone" },
    ]);
    await act(async () => {
      render(<PairingPanel settingsClient={QUIET_SETTINGS} client={fake} />);
    });
    const first = connected();

    await act(async () => {
      fake.pushConnections([
        { connection: 4, deviceId: IPAD.id, label: "ipad" },
      ]);
    });

    expect([first, connected()]).toEqual([
      [null, "Connected"],
      ["Connected", null],
    ]);
  });

  // The desktop's own half of the ruling: pause and revoke in BOTH apps.
  it("pauses the link from the connected phone's dot and resumes from the same place", async () => {
    const fake = client(on(), [
      { connection: 3, deviceId: IPHONE.id, label: "iphone" },
    ]);
    await act(async () => {
      render(<PairingPanel settingsClient={QUIET_SETTINGS} client={fake} />);
    });

    await click("iphone connected");
    await click("Pause");
    const paused = [fake.held(), screen.getByTestId("phone-link").textContent];

    await click("Phones paused");
    await click("Resume");

    expect([paused, fake.held()]).toEqual([[true, "Phones paused"], false]);
  });

  it("renders the v2 link as selectable text beside the desktop fingerprint", async () => {
    await act(async () => {
      render(
        <PairingPanel settingsClient={QUIET_SETTINGS} client={client()} />,
      );
    });

    const code = screen.getByTestId("pairing-code");
    expect({
      code: code.textContent,
      selectable: code.className.includes("select-text"),
      fingerprint: screen.getByTestId("pairing-fingerprint").textContent,
    }).toEqual({ code: LINK, selectable: true, fingerprint: DESKTOP_FP });
  });

  it("the pairing QR stays hidden until revealed and renders beside the desktop fingerprint", async () => {
    await act(async () => {
      render(
        <PairingPanel settingsClient={QUIET_SETTINGS} client={client()} />,
      );
    });
    const hidden = {
      img: screen.queryByRole("img"),
      markup: document.body.innerHTML.includes("svg+xml"),
    };

    await click("Show QR code");
    const qr = screen.getByRole("img", {
      name: "QR code of the pairing link",
    });
    const block = screen.getByTestId("pairing-qr-block");

    expect({
      hidden,
      src: qr.getAttribute("src"),
      beside: block.contains(qr),
      fingerprint: block.contains(screen.getByTestId("pairing-fingerprint")),
      hint: block.textContent?.includes(
        "Scan with the Hylla app, not the Camera app",
      ),
      link: screen.getByTestId("pairing-code").textContent,
      reveal: screen.queryByRole("button", { name: "Show QR code" }),
    }).toEqual({
      hidden: { img: null, markup: false },
      src: `data:image/svg+xml;charset=utf-8,${encodeURIComponent(QR_SVG)}`,
      beside: true,
      fingerprint: true,
      hint: true,
      link: LINK,
      reveal: null,
    });
  });

  it("labels no link as plaintext: the sealed link is the only one served", async () => {
    await act(async () => {
      render(
        <PairingPanel settingsClient={QUIET_SETTINGS} client={client()} />,
      );
    });
    const onText = document.body.textContent;
    cleanup();
    await act(async () => {
      render(
        <PairingPanel settingsClient={QUIET_SETTINGS} client={client(OFF)} />,
      );
    });

    expect({
      banner: screen.queryByTestId("pairing-insecure"),
      on: /insecure|plaintext/i.test(onText ?? ""),
      off: /insecure|plaintext/i.test(document.body.textContent ?? ""),
    }).toEqual({ banner: null, on: false, off: false });
  });

  it("lists every paired device with its label and fingerprint, or says none is paired", async () => {
    await act(async () => {
      render(
        <PairingPanel settingsClient={QUIET_SETTINGS} client={client()} />,
      );
    });
    const full = listed();
    const revokes = screen
      .getAllByRole("button", { name: /^Revoke / })
      .map((b) => b.getAttribute("aria-label"));
    cleanup();
    await act(async () => {
      render(
        <PairingPanel
          settingsClient={QUIET_SETTINGS}
          client={client(on([]))}
        />,
      );
    });

    expect({
      full,
      revokes,
      empty: listed(),
      none: screen.getByTestId("pairing-no-devices").textContent,
    }).toEqual({
      full: [
        { label: "ipad", fingerprint: IPAD.fingerprint },
        { label: "iphone", fingerprint: IPHONE.fingerprint },
      ],
      revokes: ["Revoke ipad", "Revoke iphone"],
      empty: [],
      none: "No phone is paired.",
    });
  });

  it("names a phone the desktop unpaired by itself, with the code to pair it again", async () => {
    const gone: AutoRevoked = {
      label: "ipad",
      fingerprint: IPAD.fingerprint,
      failures: 3,
    };
    await act(async () => {
      render(
        <PairingPanel
          settingsClient={QUIET_SETTINGS}
          client={client(on([IPHONE], [gone]))}
        />,
      );
    });
    const notice = screen.getByTestId("pairing-auto-revoked");

    expect({
      lines: [...notice.querySelectorAll("span")].map((s) => s.textContent),
      // The code that pairs it again is on screen beside the notice.
      code: screen.getByTestId("pairing-code").textContent,
      // The fingerprint is detail, not the first thing read.
      detail: notice.querySelector("details")?.open ?? null,
      fingerprint: screen.getByTestId("pairing-auto-revoked-fingerprint")
        .textContent,
      // Nothing was silently added to or taken from the paired list.
      paired: listed().map((d) => d.label),
      quiet: screen.queryAllByTestId("pairing-auto-revoked").length,
    }).toEqual({
      lines: [
        "Hylla unpaired ipad.",
        "Something failed 3 times to prove it was that phone.",
        "Pair it again with the code below.",
      ],
      code: LINK,
      detail: false,
      fingerprint: IPAD.fingerprint,
      paired: ["iphone"],
      quiet: 1,
    });
  });

  const AT = 1_800_000_500;
  const LAST_TRIED = `Last tried ${new Date(AT * 1000).toLocaleString()}`;

  /** Every fault line per row, in the panel's own row order. */
  function faults(): (string | null)[][] {
    return screen
      .queryAllByTestId("pairing-device")
      .map((row) =>
        [
          ...row.querySelectorAll("[data-testid=pairing-device-fault] span"),
        ].map((s) => s.textContent),
      );
  }

  // The reason belongs to the phone that failed; the row that did not fail
  // says nothing, or the panel answers for the wrong phone.
  it("says beside a phone why its last try didn't land, and only beside that phone", async () => {
    const held: PairedDevice = {
      ...IPAD,
      lastFault: { kind: "desktopPaused", atUnix: AT },
    };
    await act(async () => {
      render(<PairingPanel client={client(on([held, IPHONE]))} />);
    });
    const surface = screen.getByTestId("pairing-device-fault");

    expect([
      faults(),
      surface.getAttribute("role"),
      surface.getAttribute("data-tone"),
    ]).toEqual([
      [
        [
          "You had phones held off.",
          "Open Hylla on the phone to reconnect.",
          LAST_TRIED,
        ],
        [],
      ],
      "alert",
      "error",
    ]);
  });

  // Past tense while the hold is still on is false, and its advice cannot
  // work: the desktop goes on refusing whatever the phone does.
  it("tells a held-off phone the hold is still on, and switches once it is released", async () => {
    const held: PairedDevice = {
      ...IPAD,
      lastFault: { kind: "desktopPaused", atUnix: AT },
    };
    const fake = client(on([held]));
    await act(async () => {
      render(<PairingPanel settingsClient={QUIET_SETTINGS} client={fake} />);
    });

    await click("No phone connected");
    await click("Pause");
    const during = faults();
    await click("Phones paused");
    await click("Resume");

    expect([during, faults()]).toEqual([
      [
        [
          "Phones are held off right now.",
          "Choose Resume to let this phone back on.",
          LAST_TRIED,
        ],
      ],
      [
        [
          "You had phones held off.",
          "Open Hylla on the phone to reconnect.",
          LAST_TRIED,
        ],
      ],
    ]);
  });

  it("shows no unpaired-by-itself notice when nothing was", async () => {
    await act(async () => {
      render(
        <PairingPanel settingsClient={QUIET_SETTINGS} client={client()} />,
      );
    });

    expect(screen.queryAllByTestId("pairing-auto-revoked")).toEqual([]);
  });

  it("revokes only the chosen device and shows the list the backend returns", async () => {
    const fake = client();
    vi.mocked(fake.revokeDevice).mockResolvedValue(on([IPHONE]));
    await act(async () => {
      render(<PairingPanel settingsClient={QUIET_SETTINGS} client={fake} />);
    });

    await click("Revoke ipad");

    expect({
      calls: vi.mocked(fake.revokeDevice).mock.calls,
      rotated: vi.mocked(fake.rotate).mock.calls.length,
      list: listed().map((d) => d.label),
      alert: screen.queryByRole("alert"),
    }).toEqual({
      calls: [[IPAD.id]],
      rotated: 0,
      list: ["iphone"],
      alert: null,
    });
  });

  it("a failed revoke renders an alert and keeps the list", async () => {
    const fake = client();
    vi.mocked(fake.revokeDevice).mockRejectedValue(
      `no enrolled device has id ${IPAD.id}`,
    );
    await act(async () => {
      render(<PairingPanel settingsClient={QUIET_SETTINGS} client={fake} />);
    });

    await click("Revoke ipad");
    const alert = screen.getByRole("alert");

    expect({
      alert: alert.textContent,
      tone: alert.getAttribute("data-tone"),
      list: listed().map((d) => d.label),
    }).toEqual({
      alert: `no enrolled device has id ${IPAD.id}`,
      tone: "error",
      list: ["ipad", "iphone"],
    });
  });

  it("rotates the key only after the confirm step, and cancel rotates nothing", async () => {
    const fake = client();
    vi.mocked(fake.rotate).mockResolvedValue(on([]));
    await act(async () => {
      render(<PairingPanel settingsClient={QUIET_SETTINGS} client={fake} />);
    });

    await click("Rotate key (unpair every phone)");
    const asked = screen.getByTestId("pairing-rotate-confirm").textContent;
    const afterAsk = vi.mocked(fake.rotate).mock.calls.length;
    await click("Cancel");
    const cancelled = {
      calls: vi.mocked(fake.rotate).mock.calls.length,
      prompt: screen.queryByTestId("pairing-rotate-confirm"),
    };
    await click("Rotate key (unpair every phone)");
    await click("Rotate key");

    expect({
      asked: asked?.includes("every paired phone"),
      afterAsk,
      cancelled,
      calls: vi.mocked(fake.rotate).mock.calls.length,
      list: listed(),
      prompt: screen.queryByTestId("pairing-rotate-confirm"),
    }).toEqual({
      asked: true,
      afterAsk: 0,
      cancelled: { calls: 0, prompt: null },
      calls: 1,
      list: [],
      prompt: null,
    });
  });

  it("a failed rotation renders an alert", async () => {
    const fake = client();
    vi.mocked(fake.rotate).mockRejectedValue(
      new Error("key rotation did not land"),
    );
    await act(async () => {
      render(<PairingPanel settingsClient={QUIET_SETTINGS} client={fake} />);
    });

    await click("Rotate key (unpair every phone)");
    await click("Rotate key");

    expect(screen.getByRole("alert").textContent).toBe(
      "key rotation did not land",
    );
  });

  it("says the link is off and points at the switch, never at a file", async () => {
    await act(async () => {
      render(
        <PairingPanel settingsClient={QUIET_SETTINGS} client={client(OFF)} />,
      );
    });

    const off = screen.getByTestId("pairing-off");
    expect({
      role: off.getAttribute("role"),
      says: off.textContent,
      file: /\.toml|relaunch/i.test(document.body.textContent ?? ""),
      alert: screen.queryByRole("alert"),
      code: screen.queryByTestId("pairing-code"),
      rotate: screen
        .getByRole("button", { name: "Rotate key (unpair every phone)" })
        .hasAttribute("disabled"),
    }).toEqual({
      role: "status",
      says: "Turn Pairing on to get a pairing code.",
      file: false,
      alert: null,
      code: null,
      rotate: true,
    });
  });

  it("a listen failure is said once, under the switch, and a cleared fault turns the switch on", async () => {
    const cant =
      "Can't listen on 100.99.1.1:4960. This computer doesn't have that address. Pick one below.";
    const row = {
      enabled: true,
      listen: "100.99.1.1:4960",
      commands: [],
      tuning: {},
    };
    let listening = false;
    const settings: PhoneLinkSettingsClient = {
      settings: async () => ({
        settings: row,
        unreadable: null,
        listening,
        stopped: false,
        problem: listening ? null : cant,
        shipped: { ...row, enabled: false, listen: null },
        fullAppCommands: [],
        suggestedPort: 4960,
        alwaysAllowed: [],
      }),
      saveSettings: () => new Promise(() => {}),
      addresses: async () => [],
    };
    const fake = client();
    vi.mocked(fake.show).mockRejectedValue(cant);
    await act(async () => {
      render(<PairingPanel settingsClient={settings} client={fake} />);
    });
    const shown = screen
      .queryAllByText(cant)
      .map((n) => n.getAttribute("data-testid"));

    listening = true;
    vi.mocked(fake.show).mockResolvedValue(on());
    await act(async () => {
      fake.push(null);
    });

    expect({
      shown,
      after: screen
        .getByRole("switch", { name: "Pairing" })
        .getAttribute("aria-checked"),
      left: screen.queryAllByText(cant).length,
    }).toEqual({
      shown: ["pairing-switch-problem"],
      after: "true",
      left: 0,
    });
  });

  it("shows no header dot until the row is read, so it never guesses", async () => {
    let answer: (
      v: Awaited<ReturnType<PhoneLinkSettingsClient["settings"]>>,
    ) => void = () => {};
    const settings: PhoneLinkSettingsClient = {
      ...QUIET_SETTINGS,
      settings: () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
    };
    const shipped = await QUIET_SETTINGS.settings();
    await act(async () => {
      render(<PairingPanel settingsClient={settings} client={client()} />);
    });
    const before = screen.queryByTestId("phone-link");

    await act(async () => {
      answer(shipped);
    });
    const tone = screen
      .getByTestId("phone-link")
      .querySelector("[data-testid=link-dot]")
      ?.getAttribute("data-tone");

    expect({ before, tone }).toEqual({ before: null, tone: "live" });
  });

  it("the header dot is green only while Pairing listens", async () => {
    let row = { ...LISTENING_ROW, enabled: false };
    let listening = false;
    const settings: PhoneLinkSettingsClient = {
      settings: async () => ({
        settings: row,
        unreadable: null,
        listening,
        stopped: false,
        problem: row.enabled && !listening ? "Can't listen." : null,
        shipped: { ...LISTENING_ROW, enabled: false, listen: null },
        fullAppCommands: [],
        suggestedPort: 4960,
        alwaysAllowed: [],
      }),
      saveSettings: () => new Promise(() => {}),
      addresses: async () => [],
    };
    const fake = client(OFF);
    await act(async () => {
      render(<PairingPanel settingsClient={settings} client={fake} />);
    });
    const dot = () => {
      const button = screen
        .getByTestId("phone-link")
        .querySelector("button") as HTMLButtonElement;
      return {
        name: button.getAttribute("aria-label"),
        tone: button
          .querySelector("[data-testid=link-dot]")
          ?.getAttribute("data-tone"),
      };
    };
    const off = dot();

    row = { ...LISTENING_ROW };
    await act(async () => {
      fake.push("Can't listen.");
    });
    const failing = dot();

    listening = true;
    await act(async () => {
      fake.push(null);
    });

    expect({ off, failing, on: dot() }).toEqual({
      off: { name: "Pairing off", tone: "off" },
      failing: { name: "Pairing error", tone: "fault" },
      on: { name: "No phone connected", tone: "live" },
    });
  });

  it("shows a fault the backend pushes, then the fresh code once it clears", async () => {
    const fake = client();
    await act(async () => {
      render(<PairingPanel settingsClient={QUIET_SETTINGS} client={fake} />);
    });

    await act(async () => {
      fake.push("remote link file x is unreadable");
    });
    const alert = screen.queryByRole("alert");
    const codeDuringFault = screen.queryByTestId("pairing-code");
    const rotateDuringFault = screen
      .getByRole("button", { name: "Rotate key (unpair every phone)" })
      .hasAttribute("disabled");

    await act(async () => {
      fake.push(null);
    });

    expect({
      alert: alert?.textContent,
      tone: alert?.getAttribute("data-tone"),
      codeDuringFault,
      rotateDuringFault,
      shows: vi.mocked(fake.show).mock.calls.length,
      code: screen.queryByTestId("pairing-code")?.textContent,
      alertAfter: screen.queryByRole("alert"),
    }).toEqual({
      alert: "remote link file x is unreadable",
      tone: "error",
      codeDuringFault: null,
      rotateDuringFault: false,
      shows: 2,
      code: LINK,
      alertAfter: null,
    });
  });
});
