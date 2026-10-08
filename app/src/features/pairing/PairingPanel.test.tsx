// @vitest-environment jsdom

import { foldOpen } from "@/components/ui/fold-bar.test-support";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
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
  type PairRequest,
} from "./PairingPanel";
import type { PhoneLinkSettingsClient } from "./PhoneLinkSettings";

afterEach(cleanup);

const LINK = `http://192.168.1.20:4960/#v=2&k=${"cd".repeat(32)}&p=${"ab".repeat(32)}`;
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

const ASKING: PairRequest = {
  id: "7",
  label: "Evan's iPhone",
  fingerprint: "4444:5555:6666:7777:8888:9999:aaaa:bbbb",
  code: "482 913",
};

/** A second phone on the same code, sending the same name. */
const RACER: PairRequest = {
  id: "8",
  label: "Evan's iPhone",
  fingerprint: "cccc:dddd:eeee:ffff:0000:1111:2222:3333",
  code: "071 556",
};

function on(
  devices: PairedDevice[] = [IPAD, IPHONE],
  autoRevoked: AutoRevoked[] = [],
  requests: PairRequest[] = [],
): PairingView {
  return {
    state: "on",
    link: LINK,
    qrSvg: QR_SVG,
    expiresAtUnix: 1_900_000_000,
    fingerprint: DESKTOP_FP,
    devices,
    autoRevoked,
    requests,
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
    missingShipped: [],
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
  pushRequests: () => void;
  held: () => boolean;
} {
  let listener: FaultListener = () => {};
  let asked: () => void = () => {};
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
    decide: vi.fn(async () => view),
    onFault: vi.fn(async (next: FaultListener) => {
      listener = next;
      return () => {};
    }),
    onRequests: vi.fn(async (next: () => void) => {
      asked = next;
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
    pushRequests: () => asked(),
    showing: vi.fn(async () => {}),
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

/** Opens More settings from its bar, where it is not open already. */
async function openMore() {
  if (foldOpen(screen.getByTestId("pairing-more"))) return;
  await act(async () => {
    fireEvent.click(screen.getByText("More settings", { exact: true }));
  });
  expect(foldOpen(screen.getByTestId("pairing-more"))).toBe(true);
}

async function mount(fake: PairingClient, copy?: (t: string) => Promise<void>) {
  await act(async () => {
    render(
      <PairingPanel
        settingsClient={QUIET_SETTINGS}
        client={fake}
        copy={copy}
      />,
    );
  });
}

describe("PairingPanel: the first screen", () => {
  it("shows the QR at once, large, with one line saying what to do", async () => {
    await mount(client(on([])));

    const qr = screen.getByRole("img", {
      name: "Pairing QR code for this computer",
    });
    expect({
      src: qr.getAttribute("src"),
      reveal: screen.queryByRole("button", { name: /show qr/i }),
      next: screen.getByTestId("pairing-qr-block").textContent,
    }).toEqual({
      src: `data:image/svg+xml;charset=utf-8,${encodeURIComponent(QR_SVG)}`,
      reveal: null,
      next: "On your phone, open Hylla and tap Scan QR code.No camera?Copy link",
    });
  });

  it("never draws the link's secret as text; Copy link puts it on the clipboard", async () => {
    const copy = vi.fn(async (_t: string) => {});
    await mount(client(on([])), copy);
    const drawn = document.body.textContent ?? "";

    await click("Copy link");

    expect({
      drawn: drawn.includes("ab".repeat(32)) || drawn.includes("#v=2"),
      copied: copy.mock.calls,
      said: screen.getByTestId("pairing-copied").textContent,
    }).toEqual({
      drawn: false,
      copied: [[LINK]],
      said: "Copied. Paste it in Hylla on your phone.",
    });
  });

  it("keeps fingerprints, the key rotation and the address form folded under More settings", async () => {
    await mount(client(on([])));
    const more = screen.getByTestId("pairing-more");

    expect({
      open: foldOpen(more),
      fingerprint: more.contains(screen.getByTestId("pairing-fingerprint")),
      // Folded away, so out of what a screen reader is given until opened.
      rotate: more.contains(
        screen.getByRole("button", {
          name: "Rotate key (unpair every phone)",
          hidden: true,
        }),
      ),
      address: more.contains(screen.getByLabelText("Address")),
    }).toEqual({ open: false, fingerprint: true, rotate: true, address: true });
  });

  it("labels no link as plaintext: the sealed link is the only one served", async () => {
    await mount(client());
    const onText = document.body.textContent;
    cleanup();
    await mount(client(OFF));

    expect({
      on: /insecure|plaintext/i.test(onText ?? ""),
      off: /insecure|plaintext/i.test(document.body.textContent ?? ""),
    }).toEqual({ on: false, off: false });
  });

  it("off shows no code and nothing to act on but the switch", async () => {
    await mount(client(OFF));

    expect({
      qr: screen.queryByTestId("pairing-qr"),
      alert: screen.queryByRole("alert"),
      file: /\.toml|relaunch/i.test(document.body.textContent ?? ""),
      rotate: screen
        .getByRole("button", {
          name: "Rotate key (unpair every phone)",
          hidden: true,
        })
        .hasAttribute("disabled"),
    }).toEqual({ qr: null, alert: null, file: false, rotate: true });
  });
});

describe("PairingPanel: a phone that scanned", () => {
  it("asks Allow or Deny in the code's place the moment a phone waits", async () => {
    const fake = client(on([]));
    await mount(fake);
    vi.mocked(fake.show).mockResolvedValue(on([], [], [ASKING]));

    await act(async () => {
      fake.pushRequests();
    });
    const ask = screen.getByTestId("pairing-request");

    expect({
      question: ask.querySelector("p")?.textContent,
      check: [...ask.querySelectorAll("p")].map((p) => p.textContent).slice(1),
      qr: screen.queryByTestId("pairing-qr"),
      buttons: [...ask.querySelectorAll("button")].map(
        (b) => b.textContent || b.getAttribute("aria-label"),
      ),
      fingerprintFolded: !foldOpen(within(ask).getByText("Phone fingerprint")),
      live: ask.closest("[aria-live]")?.getAttribute("aria-live"),
      count: screen.queryByTestId("pairing-request-count"),
      // Deny, never Allow, takes Enter.
      focused: document.activeElement?.textContent,
    }).toEqual({
      question: "Allow “Evan's iPhone” to use this computer?",
      check: ["Allow only if your phone shows:", "482 913"],
      qr: null,
      buttons: ["Allow", "Deny", "Show phone fingerprint"],
      fingerprintFolded: true,
      live: "polite",
      count: null,
      focused: "Deny",
    });
  });

  // The main window stays quiet only while this panel says it is up.
  it("says it is showing while mounted and that it is gone once unmounted", async () => {
    const fake = client(on([]));
    await mount(fake);
    const mounted = vi.mocked(fake.showing).mock.calls.map((c) => c[0]);
    cleanup();
    expect({
      mounted,
      after: vi.mocked(fake.showing).mock.calls.map((c) => c[0]),
    }).toEqual({ mounted: [true], after: [true, false] });
  });

  // Names are whatever a phone sends: two cards named alike differ only by
  // the code, so each shows its own and the owner allows by the code.
  it("with two phones waiting, says how many and gives each its own code and answer", async () => {
    const fake = client(on([], [], [ASKING, RACER]));
    vi.mocked(fake.decide).mockResolvedValue(
      on([{ ...IPHONE, label: RACER.label }]),
    );
    await mount(fake);
    const cards = screen.getAllByTestId("pairing-request");
    const shown = {
      count: screen.getByTestId("pairing-request-count").textContent,
      codes: screen
        .getAllByTestId("pairing-request-code")
        .map((c) => c.textContent),
    };

    await act(async () => {
      fireEvent.click(
        [...cards[1].querySelectorAll("button")].find(
          (b) => b.textContent === "Allow",
        ) as HTMLButtonElement,
      );
    });

    expect({
      shown,
      sent: vi.mocked(fake.decide).mock.calls,
      left: screen.queryAllByTestId("pairing-request").length,
    }).toEqual({
      shown: {
        count: "2 phones are waiting. Allow only yours.",
        codes: ["482 913", "071 556"],
      },
      sent: [[RACER.id, true]],
      left: 0,
    });
  });

  it("an Allow that did not land says so and pairs nothing", async () => {
    const fake = client(on([], [], [ASKING]));
    vi.mocked(fake.decide).mockRejectedValue(
      "That code no longer works. Scan the new one.",
    );
    await mount(fake);

    await click("Allow");

    expect({
      alert: screen.getByRole("alert").textContent,
      paired: screen.queryByTestId("pairing-just-paired"),
    }).toEqual({
      alert: "That code no longer works. Scan the new one.",
      paired: null,
    });
  });

  // A paired line that outlives its phone says something false, and hides
  // the code the next pairing needs.
  it.each([
    ["Revoke", "revokeDevice"],
    ["Rotate key", "rotate"],
  ] as const)("the paired line leaves with the phone on %s", async (_, act_) => {
    const paired = { ...IPHONE, label: ASKING.label };
    const fake = client(on([], [], [ASKING]));
    vi.mocked(fake.decide).mockResolvedValue(on([paired]));
    vi.mocked(fake[act_]).mockResolvedValue(on([]));
    await mount(fake);
    await click("Allow");
    const before = screen.getByTestId("pairing-just-paired").textContent;

    if (act_ === "revokeDevice") {
      await click(`Revoke ${paired.label}`);
    } else {
      await openMore();
      await click("Rotate key (unpair every phone)");
      await click("Rotate key");
    }

    expect({
      before,
      after: screen.queryByTestId("pairing-just-paired"),
      qr: screen.queryByTestId("pairing-qr") !== null,
    }).toEqual({ before: "✓ Evan's iPhone is paired.", after: null, qr: true });
  });

  it("Allow sends the answer, then names the phone and puts the code away", async () => {
    const fake = client(on([], [], [ASKING]));
    vi.mocked(fake.decide).mockResolvedValue(
      on([{ ...IPHONE, label: ASKING.label }]),
    );
    await mount(fake);

    await click("Allow");

    expect({
      sent: vi.mocked(fake.decide).mock.calls,
      said: screen.getByTestId("pairing-just-paired").textContent,
      qr: screen.queryByTestId("pairing-qr"),
      another: screen.getByRole("button", { name: "Pair another phone" })
        .textContent,
    }).toEqual({
      sent: [[ASKING.id, true]],
      said: "✓ Evan's iPhone is paired.",
      qr: null,
      another: "Pair another phone",
    });
  });

  it("Deny sends the answer and the code comes back, nothing paired", async () => {
    const fake = client(on([], [], [ASKING]));
    vi.mocked(fake.decide).mockResolvedValue(on([]));
    await mount(fake);

    await click("Deny");

    expect({
      sent: vi.mocked(fake.decide).mock.calls,
      qr: screen.queryByTestId("pairing-qr") !== null,
      paired: listed(),
    }).toEqual({ sent: [[ASKING.id, false]], qr: true, paired: [] });
  });

  // With a phone paired the code sits behind "Pair another phone", so a Deny
  // would leave nothing on screen to show it worked.
  it("Deny says it worked and shows the new code, even with a phone paired", async () => {
    const onLink = [{ connection: 1, deviceId: IPHONE.id, label: "iphone" }];
    const fake = client(on([IPHONE], [], [ASKING]), onLink);
    vi.mocked(fake.decide).mockResolvedValue(on([IPHONE]));
    await mount(fake);

    await click("Deny");
    const after = {
      said: screen.queryByTestId("pairing-denied")?.textContent ?? null,
      role: screen.queryByTestId("pairing-denied")?.getAttribute("role"),
      qr: screen.queryByTestId("pairing-qr") !== null,
    };
    vi.mocked(fake.show).mockResolvedValue(on([IPHONE], [], [ASKING]));
    await act(async () => {
      fake.pushRequests();
    });

    expect({
      after,
      nextScan: screen.queryByTestId("pairing-denied"),
    }).toEqual({
      after: { said: "Denied. New code shown.", role: "status", qr: true },
      nextScan: null,
    });
  });

  it("a Deny that did not land claims nothing", async () => {
    const fake = client(on([], [], [ASKING]));
    vi.mocked(fake.decide).mockRejectedValue(
      "Denied, but the code could not be replaced and still works. Turn Pairing off and on.",
    );
    await mount(fake);

    await click("Deny");

    expect(screen.queryByTestId("pairing-denied")).toBe(null);
  });

  it("Pair another phone shows a fresh code", async () => {
    const fake = client(on([IPHONE]), [
      { connection: 1, deviceId: IPHONE.id, label: "iphone" },
    ]);
    await mount(fake);
    const before = screen.queryByTestId("pairing-qr");

    await click("Pair another phone");

    expect([before, screen.queryByTestId("pairing-qr") !== null]).toEqual([
      null,
      true,
    ]);
  });
});

describe("PairingPanel: paired phones", () => {
  it("marks which paired phones are on the link, and follows them live", async () => {
    const fake = client(on(), [
      { connection: 3, deviceId: IPHONE.id, label: "iphone" },
    ]);
    await mount(fake);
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
    await mount(fake);

    await click("iphone connected");
    await click("Pause");
    const paused = [fake.held(), screen.getByTestId("phone-link").textContent];

    await click("Phones paused");
    await click("Resume");

    expect([paused, fake.held()]).toEqual([[true, "Phones paused"], false]);
  });

  it("lists every paired device with its label and fingerprint, and lists nothing when none is", async () => {
    await mount(client());
    const full = listed();
    const revokes = screen
      .getAllByRole("button", { name: /^Revoke / })
      .map((b) => b.getAttribute("aria-label"));
    cleanup();
    await mount(client(on([])));

    expect({ full, revokes, empty: listed() }).toEqual({
      full: [
        { label: "ipad", fingerprint: IPAD.fingerprint },
        { label: "iphone", fingerprint: IPHONE.fingerprint },
      ],
      revokes: ["Revoke ipad", "Revoke iphone"],
      empty: [],
    });
  });

  it("names a phone the desktop unpaired by itself, with the code to pair it again", async () => {
    const gone: AutoRevoked = {
      label: "ipad",
      fingerprint: IPAD.fingerprint,
      failures: 3,
    };
    await mount(client(on([IPHONE], [gone])));
    const notice = screen.getByTestId("pairing-auto-revoked");

    expect({
      lines: [...notice.querySelectorAll(":scope > span")].map(
        (s) => s.textContent,
      ),
      qr: screen.queryByTestId("pairing-qr") !== null,
      detail: foldOpen(within(notice).getByText("Details")),
      fingerprint: screen.getByTestId("pairing-auto-revoked-fingerprint")
        .textContent,
      paired: listed().map((d) => d.label),
    }).toEqual({
      lines: [
        "Hylla unpaired ipad.",
        "Something failed 3 times to prove it was that phone.",
        "Scan the code again to pair it.",
      ],
      qr: true,
      detail: false,
      fingerprint: IPAD.fingerprint,
      paired: ["iphone"],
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
    await mount(fake);

    await click("Waiting for your phone");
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

  it("revokes only the chosen device and shows the list the backend returns", async () => {
    const fake = client();
    vi.mocked(fake.revokeDevice).mockResolvedValue(on([IPHONE]));
    await mount(fake);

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
    await mount(fake);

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
});

describe("PairingPanel: More settings", () => {
  it("rotates the key only after the confirm step, and cancel rotates nothing", async () => {
    const fake = client();
    vi.mocked(fake.rotate).mockResolvedValue(on([]));
    await mount(fake);

    await openMore();
    await click("Rotate key (unpair every phone)");
    const asked = screen.getByTestId("pairing-rotate-confirm").textContent;
    const afterAsk = vi.mocked(fake.rotate).mock.calls.length;
    await click("Cancel");
    const cancelled = {
      calls: vi.mocked(fake.rotate).mock.calls.length,
      prompt: screen.queryByTestId("pairing-rotate-confirm"),
    };
    await openMore();
    await click("Rotate key (unpair every phone)");
    await click("Rotate key");

    expect({
      asked: asked?.includes("Every paired phone"),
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
    await mount(fake);

    await openMore();
    await click("Rotate key (unpair every phone)");
    await click("Rotate key");

    expect(screen.getByRole("alert").textContent).toBe(
      "key rotation did not land",
    );
  });
});

describe("PairingPanel: faults", () => {
  it("a listen failure is said once, under the switch, and a cleared fault turns the switch on", async () => {
    const cant =
      "Can't listen on 100.99.1.1:4960. This computer doesn't have that address. Choose Change address.";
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
        missingShipped: [],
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
    const name = screen
      .getByTestId("phone-link")
      .querySelector("button")
      ?.getAttribute("aria-label");

    expect({ before, name }).toEqual({
      before: null,
      name: "Waiting for your phone",
    });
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
        missingShipped: [],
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
      on: { name: "Waiting for your phone", tone: "off" },
    });
  });

  it("shows a fault the backend pushes, then the fresh code once it clears", async () => {
    const fake = client(on([]));
    await mount(fake);

    await act(async () => {
      fake.push("remote link file x is unreadable");
    });
    const alert = screen.queryByRole("alert");
    const codeDuringFault = screen.queryByTestId("pairing-qr");

    await act(async () => {
      fake.push(null);
    });

    expect({
      alert: alert?.textContent,
      tone: alert?.getAttribute("data-tone"),
      codeDuringFault,
      shows: vi.mocked(fake.show).mock.calls.length,
      code: screen.queryByTestId("pairing-qr") !== null,
      alertAfter: screen.queryByRole("alert"),
    }).toEqual({
      alert: "remote link file x is unreadable",
      tone: "error",
      codeDuringFault: null,
      shows: 2,
      code: true,
      alertAfter: null,
    });
  });
});

describe("PairingPanel: allowing a phone that may start nothing", () => {
  const FULL_APP = ["pty_open", "shell_run_command"];

  function saving(commands: string[]) {
    let row = { ...LISTENING_ROW, commands };
    const view = () => ({
      settings: row,
      unreadable: null,
      listening: true,
      stopped: false,
      problem: null,
      shipped: { ...LISTENING_ROW, enabled: false, listen: null },
      fullAppCommands: FULL_APP,
      missingShipped: [],
      suggestedPort: 4960,
      alwaysAllowed: [],
    });
    return {
      settings: vi.fn(async () => view()),
      saveSettings: vi.fn(async (s: typeof row) => {
        row = s;
        return view();
      }),
      addresses: vi.fn(async () => []),
      commands: () => row.commands,
    };
  }

  async function allowWith(settings: PhoneLinkSettingsClient) {
    const fake = client(on([], [], [ASKING]));
    vi.mocked(fake.decide).mockResolvedValue(
      on([{ ...IPHONE, label: ASKING.label }]),
    );
    await act(async () => {
      render(<PairingPanel settingsClient={settings} client={fake} />);
    });
    await click("Allow");
  }

  it("asks right then whether it may use the whole app, and Allow saves that", async () => {
    const settings = saving([]);
    await allowWith(settings);
    const asked = screen.getByTestId("phone-scope-ask").textContent;

    await click("Allow");

    expect({
      asked,
      commands: settings.commands(),
      after: screen.queryByTestId("phone-scope-ask"),
      emptyLine: screen.queryByTestId("phone-link-starts-nothing"),
    }).toEqual({
      asked:
        "Let “Evan's iPhone” use the whole app?It can open terminals and run commands here.Choose less to pick what it may start.AllowChoose less",
      commands: FULL_APP,
      after: null,
      emptyLine: null,
    });
  });

  it("Choose less opens the list and saves nothing", async () => {
    const settings = saving([]);
    await allowWith(settings);

    vi.useFakeTimers();
    try {
      await click("Choose less");
      await act(async () => {
        vi.runAllTimers();
      });
    } finally {
      vi.useRealTimers();
    }

    expect({
      saves: settings.saveSettings.mock.calls.length,
      open: foldOpen(screen.getByTestId("pairing-more")),
      focused: document.activeElement,
    }).toEqual({
      saves: 0,
      open: true,
      focused: screen.getByTestId("phone-link-commands"),
    });
  });

  it("a phone that may already start something is not asked", async () => {
    await allowWith(saving(["pty_open"]));
    expect(screen.queryByTestId("phone-scope-ask")).toBe(null);
  });
});
