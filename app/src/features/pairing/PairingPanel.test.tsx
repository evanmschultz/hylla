// @vitest-environment jsdom

import { foldOpen } from "@/components/ui/fold-bar.test-support";
import { REMOTE_FAULT_EVENT } from "@/lib/remote/PhoneLinkFault";
import { REMOTE_CONNECTIONS_EVENT } from "@/lib/remote/phoneLink";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  type Answer,
  clearDesktop,
  NETWORK_CHECK_SHIPPED,
  NEVER,
  type PairingDesktop,
  pairingDesktop,
  ROUTES_SHIPPED,
  routesRow,
} from "./desktop.test-support";
import {
  type AutoRevoked,
  type LiveConnection,
  type PairedDevice,
  PairingPanel,
  type PairingView,
  type PairRequest,
  REMOTE_PAIR_REQUESTS_EVENT,
} from "./PairingPanel";
import type { PhoneLinkSettingsView } from "./PhoneLinkSettings";

afterEach(async () => {
  cleanup();
  await clearDesktop();
});

const LINK = `http://192.168.1.20:4960/#v=2&k=${"cd".repeat(32)}&p=${"ab".repeat(32)}`;
const DESKTOP_FP = "aaaa:bbbb:cccc:dddd:eeee:ffff:0000:1111";
const QR_SVG =
  '<?xml version="1.0" standalone="yes"?><svg xmlns="http://www.w3.org/2000/svg" width="29" height="29"><path d="M4 4h7v7H4z"/></svg>';

const CAMERA_SVG =
  '<svg xmlns="http://www.w3.org/2000/svg"><path d="M1 1h5"/></svg>';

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
  removedProblem: string | null = null,
  camera: Extract<PairingView, { state: "on" }>["camera"] = {
    kind: "ready",
    svg: CAMERA_SVG,
  },
): PairingView {
  return {
    state: "on",
    link: LINK,
    qrSvg: QR_SVG,
    camera,
    expiresAtUnix: 1_900_000_000,
    fingerprint: DESKTOP_FP,
    devices,
    autoRevoked,
    requests,
    removedProblem,
  };
}

const OFF: PairingView = { state: "off" };

const LISTENING_ROW = {
  enabled: true,
  listen: "127.0.0.1:4960",
  commands: [],
  tuning: {},
};

/** `remote_link_settings_show`'s answer: on and listening, unless told otherwise. */
function settingsView(
  over: Partial<PhoneLinkSettingsView> = {},
): PhoneLinkSettingsView {
  return {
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
    ...over,
  };
}

/** Pairing on and listening, and never saving: these tests are about pairing. */
const QUIET_SETTINGS: Record<string, Answer> = {
  remote_link_settings_show: () => settingsView(),
  remote_link_settings_save: NEVER,
  remote_link_addresses: NEVER,
  remote_link_routes_show: () => ROUTES_SHIPPED,
  remote_link_network_check_show: () => NETWORK_CHECK_SHIPPED,
};

/**
 * The desktop with pairing answering `view` to every read and action, and
 * `live` on the link; `settings` answers the phone link row.
 */
function desktop(
  view: PairingView = on(),
  live: LiveConnection[] = [],
  settings: Record<string, Answer> = QUIET_SETTINGS,
): PairingDesktop {
  return pairingDesktop({
    remote_pairing_show: () => view,
    remote_device_revoke: () => view,
    remote_link_rotate: () => view,
    remote_pairing_decide: () => view,
    remote_connections: () => live,
    ...settings,
  });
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

async function mount() {
  await act(async () => {
    render(<PairingPanel />);
  });
}

describe("PairingPanel: the first screen", () => {
  afterEach(() => {
    Reflect.deleteProperty(navigator, "clipboard");
  });

  it("shows the QR at once, large, with one line saying what to do", async () => {
    desktop(on([]));
    await mount();

    const qr = screen.getByRole("img", {
      name: "Pairing QR code for Hylla’s scanner",
    });
    expect({
      src: qr.getAttribute("src"),
      reveal: screen.queryByRole("button", { name: /show qr/i }),
      next: screen.getByTestId("scan-instructions").textContent,
    }).toEqual({
      src: `data:image/svg+xml;charset=utf-8,${encodeURIComponent(QR_SVG)}`,
      reveal: null,
      next: "On your iPhone or iPad, open Hylla and tap Scan QR code.",
    });
  });

  it("switches one code and its live instructions without changing Copy link", async () => {
    const writeText = vi.fn(async (_t: string) => {});
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });
    desktop(on([]));
    await mount();
    const block = within(screen.getByTestId("pairing-qr-block"));
    const instructions = block.getByTestId("scan-instructions");
    expect(instructions.getAttribute("role")).toBe("status");
    expect(instructions.parentElement?.closest("[aria-live]")).toBeNull();
    const hylla = block.getByRole("radio", {
      name: "Scan in Hylla (including older versions)",
      checked: true,
    });
    const camera = block.getByRole("radio", {
      name: "Scan with Camera (requires updated Hylla)",
    });
    fireEvent.click(camera);
    expect(block.getAllByRole("img")).toHaveLength(1);
    expect(
      block
        .getByRole("img", { name: "Pairing QR code for iPhone or iPad Camera" })
        .getAttribute("src"),
    ).toBe(
      `data:image/svg+xml;charset=utf-8,${encodeURIComponent(CAMERA_SVG)}`,
    );
    expect(instructions.textContent).toContain("open Camera");
    await click("Copy link");
    expect(writeText.mock.calls).toEqual([[LINK]]);
    fireEvent.click(hylla);
    expect(instructions.textContent).toContain("open Hylla");
    expect(block.getAllByRole("img")).toHaveLength(1);
    expect(block.getByRole("img").getAttribute("alt")).toBe(
      "Pairing QR code for Hylla’s scanner",
    );
  });

  it.each([
    ["address", "one or more addresses"],
    ["tooLong", "too many addresses for a Camera code"],
  ] as const)("keeps Hylla scanning and explains the Camera limit: %s", async (kind, reason) => {
    desktop(on([], [], [], null, { kind }));
    await mount();
    const block = within(screen.getByTestId("pairing-qr-block"));
    expect(block.queryByRole("radio")).toBeNull();
    expect(block.getByRole("img").getAttribute("alt")).toBe(
      "Pairing QR code for Hylla’s scanner",
    );
    expect(block.getByText(/Camera is unavailable/).textContent).toContain(
      reason,
    );
    expect(block.getByRole("button", { name: "Copy link" })).toBeTruthy();
  });

  it("never draws the link's secret as text; Copy link puts it on the clipboard", async () => {
    const writeText = vi.fn(async (_t: string) => {});
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });
    desktop(on([]));
    await mount();
    const drawn = document.body.textContent ?? "";

    await click("Copy link");

    expect({
      drawn: drawn.includes("ab".repeat(32)) || drawn.includes("#v=2"),
      copied: writeText.mock.calls,
      said: screen.getByTestId("pairing-copied").textContent,
    }).toEqual({
      drawn: false,
      copied: [[LINK]],
      said: "Copied. Paste it in Hylla on your iPhone or iPad.",
    });
  });

  it("a copy the system refuses says so and claims nothing", async () => {
    Object.defineProperty(navigator, "clipboard", {
      value: {
        writeText: async () => {
          throw new Error("Write permission denied.");
        },
      },
      configurable: true,
    });
    desktop(on([]));
    await mount();

    await click("Copy link");

    expect({
      alert: screen.getByRole("alert").textContent,
      said: screen.getByTestId("pairing-copied").textContent,
    }).toEqual({
      alert: "Couldn't copy the link.",
      said: "",
    });
  });

  it("keeps fingerprints, the key rotation and the address form folded under More settings", async () => {
    desktop(on([]));
    await mount();
    const more = screen.getByTestId("pairing-more");

    expect({
      open: foldOpen(more),
      fingerprint: more.contains(screen.getByTestId("pairing-fingerprint")),
      // Folded away, so out of what a screen reader is given until opened.
      rotate: more.contains(
        screen.getByRole("button", {
          name: "Rotate key (unpair every device)",
          hidden: true,
        }),
      ),
      address: more.contains(screen.getByLabelText("Address")),
    }).toEqual({ open: false, fingerprint: true, rotate: true, address: true });
  });

  it("labels no link as plaintext: the sealed link is the only one served", async () => {
    desktop();
    await mount();
    const onText = document.body.textContent;
    cleanup();
    await clearDesktop();
    desktop(OFF);
    await mount();

    expect({
      on: /insecure|plaintext/i.test(onText ?? ""),
      off: /insecure|plaintext/i.test(document.body.textContent ?? ""),
    }).toEqual({ on: false, off: false });
  });

  it("off shows no code and nothing to act on but the switch", async () => {
    desktop(OFF);
    await mount();

    expect({
      qr: screen.queryByTestId("pairing-qr"),
      alert: screen.queryByRole("alert"),
      file: /\.toml|relaunch/i.test(document.body.textContent ?? ""),
      rotate: screen
        .getByRole("button", {
          name: "Rotate key (unpair every device)",
          hidden: true,
        })
        .hasAttribute("disabled"),
    }).toEqual({ qr: null, alert: null, file: false, rotate: true });
  });
});

describe("PairingPanel: a phone that scanned", () => {
  it("asks Allow or Deny in the code's place the moment a phone waits", async () => {
    const d = desktop(on([]));
    await mount();
    d.answer("remote_pairing_show", () => on([], [], [ASKING]));

    await d.broadcast(REMOTE_PAIR_REQUESTS_EVENT, [ASKING]);
    const ask = screen.getByTestId("pairing-request");

    expect({
      question: ask.querySelector("p")?.textContent,
      check: [...ask.querySelectorAll("p")].map((p) => p.textContent).slice(1),
      qr: screen.queryByTestId("pairing-qr"),
      buttons: [...ask.querySelectorAll("button")].map(
        (b) => b.textContent || b.getAttribute("aria-label"),
      ),
      fingerprintFolded: !foldOpen(within(ask).getByText("Device fingerprint")),
      live: ask.closest("[aria-live]")?.getAttribute("aria-live"),
      count: screen.queryByTestId("pairing-request-count"),
      // Deny, never Allow, takes Enter.
      focused: document.activeElement?.textContent,
    }).toEqual({
      question: "Allow “Evan's iPhone” to use this computer?",
      check: ["Allow only if your device shows:", "482 913"],
      qr: null,
      buttons: ["Allow", "Deny", "Show device fingerprint"],
      fingerprintFolded: true,
      live: "polite",
      count: null,
      focused: "Deny",
    });
  });

  // The main window stays quiet only while this panel says it is up.
  it("says it is showing while mounted and that it is gone once unmounted", async () => {
    const d = desktop(on([]));
    await mount();
    const mounted = d.calls("remote_pairing_panel");
    cleanup();
    expect({ mounted, after: d.calls("remote_pairing_panel") }).toEqual({
      mounted: [{ shown: true }],
      after: [{ shown: true }, { shown: false }],
    });
  });

  // The computer listens on the next pairing's networks only while a code is
  // on screen: the panel says when it draws one and when it stops.
  it("says the code is shown while it is drawn, and gone once unmounted", async () => {
    const d = desktop(on([]));
    await mount();
    const drawn = {
      qr: screen.queryByTestId("pairing-qr") !== null,
      calls: d.calls("remote_pairing_offering"),
    };
    cleanup();
    expect({ drawn, after: d.calls("remote_pairing_offering") }).toEqual({
      drawn: { qr: true, calls: [{ shown: true }] },
      after: [{ shown: true }, { shown: false }],
    });
  });

  it("with a phone on the link says no code is shown until Pair another device draws one", async () => {
    const d = desktop(on([IPHONE]), [
      { connection: 1, deviceId: IPHONE.id, label: "iphone" },
    ]);
    await mount();
    const notice = screen.getByTestId("pairing-code-status");
    expect(notice.getAttribute("role")).toBe("status");
    expect(notice.hasAttribute("aria-label")).toBe(false);
    expect(notice.textContent).toBe("");
    const hidden = {
      qr: screen.queryByTestId("pairing-qr"),
      calls: d.calls("remote_pairing_offering"),
    };
    await click("Pair another device");
    expect(screen.getByTestId("pairing-code-status")).toBe(notice);
    expect(notice.textContent).toBe("Pairing code shown for another device.");
    expect({
      hidden,
      shown: d.calls("remote_pairing_offering"),
      qr: screen.queryByTestId("pairing-qr") !== null,
    }).toEqual({
      hidden: { qr: null, calls: [] },
      shown: [{ shown: true }],
      qr: true,
    });
  });

  it("names why the computer cannot listen for the code it shows", async () => {
    const d = desktop(on([]));
    const why =
      "Can't listen on 192.0.2.1:4960. It isn't this computer's home network or Tailscale address now. Choose Change address.";
    d.answer("remote_pairing_offering", () => {
      throw why;
    });
    await mount();
    expect(
      screen
        .getAllByRole("alert")
        .map((a) => a.textContent)
        .some((t) => t?.includes("Can't listen on 192.0.2.1:4960")),
    ).toBe(true);
  });

  // The ruling: an address on no network is named, with the act that fixes it,
  // before any code is shown. These are the backend's own answers to the
  // panel's reads (`an_address_this_machine_lacks_is_named_with_change_address_
  // whether_or_not_a_code_shows` in `src-tauri/src/lib.rs`).
  it("an address on no network is named once with Change address, never Join Wi-Fi, and no code is offered", async () => {
    const why =
      "Can't listen on 192.0.2.1:4960. It isn't this computer's home network or Tailscale address now. Choose Change address.";
    const d = desktop(on([]), [], {
      ...QUIET_SETTINGS,
      remote_link_settings_show: () =>
        settingsView({
          settings: { ...LISTENING_ROW, listen: "192.0.2.1:4960" },
          listening: false,
          problem: why,
        }),
    });
    d.answer("remote_pairing_show", () => {
      throw why;
    });
    await mount();
    await waitFor(() =>
      expect(screen.getByTestId("pairing-switch-problem").textContent).toBe(
        why,
      ),
    );
    const said = screen.getAllByRole("alert").map((a) => a.textContent ?? "");
    expect({
      named: said.filter((t) => t.includes("192.0.2.1:4960")).length,
      wifi: document.body.textContent?.includes("Wi-Fi"),
      change: screen.queryByRole("button", { name: "Change address" }) !== null,
      qr: screen.queryByTestId("pairing-qr"),
      offered: d.calls("remote_pairing_offering"),
    }).toEqual({ named: 1, wifi: false, change: true, qr: null, offered: [] });
  });

  // Names are whatever a phone sends: two cards named alike differ only by
  // the code, so each shows its own and the owner allows by the code.
  it("with two phones waiting, says how many and gives each its own code and answer", async () => {
    const d = desktop(on([], [], [ASKING, RACER]));
    d.answer("remote_pairing_decide", () =>
      on([{ ...IPHONE, label: RACER.label }]),
    );
    await mount();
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
      sent: d.calls("remote_pairing_decide"),
      left: screen.queryAllByTestId("pairing-request").length,
    }).toEqual({
      shown: {
        count: "2 devices are waiting. Allow only yours.",
        codes: ["482 913", "071 556"],
      },
      sent: [{ id: RACER.id, allow: true }],
      left: 0,
    });
  });

  it("an Allow that did not land says so and pairs nothing", async () => {
    const d = desktop(on([], [], [ASKING]));
    d.answer("remote_pairing_decide", () => {
      throw "That code no longer works. Scan the new one.";
    });
    await mount();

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
    ["Revoke", "remote_device_revoke"],
    ["Rotate key", "remote_link_rotate"],
  ] as const)("the paired line leaves with the phone on %s", async (_, cmd) => {
    const paired = { ...IPHONE, label: ASKING.label };
    const d = desktop(on([], [], [ASKING]));
    d.answer("remote_pairing_decide", () => on([paired]));
    d.answer(cmd, () => on([]));
    await mount();
    await click("Allow");
    const before = screen.getByTestId("pairing-just-paired").textContent;

    if (cmd === "remote_device_revoke") {
      await click(`Revoke ${paired.label}`);
    } else {
      await openMore();
      await click("Rotate key (unpair every device)");
      await click("Rotate key");
    }

    expect({
      before,
      after: screen.queryByTestId("pairing-just-paired"),
      qr: screen.queryByTestId("pairing-qr") !== null,
    }).toEqual({
      before: "Evan's iPhone: Allowed, waiting for the device.",
      after: null,
      qr: true,
    });
  });

  it("Allow sends the answer, then names the phone and puts the code away", async () => {
    const d = desktop(on([], [], [ASKING]));
    d.answer("remote_pairing_decide", () =>
      on([{ ...IPHONE, label: ASKING.label }]),
    );
    await mount();

    await click("Allow");

    expect({
      sent: d.calls("remote_pairing_decide"),
      said: screen.getByTestId("pairing-just-paired").textContent,
      qr: screen.queryByTestId("pairing-qr"),
      another: screen.getByRole("button", { name: "Pair another device" })
        .textContent,
    }).toEqual({
      sent: [{ id: ASKING.id, allow: true }],
      said: "Evan's iPhone: Allowed, waiting for the device.",
      qr: null,
      another: "Pair another device",
    });
  });

  it("does not suggest revoking an older grant before the phone opens", async () => {
    desktop(on([IPAD]));
    await mount();
    expect(
      screen.getByText(/Allowed before this update/).getAttribute("role"),
    ).toBe("status");
    expect(screen.queryByText(/revoke access and scan/i)).toBeNull();
  });

  it("announces a link only after a confirmed connection, and keeps it after disconnect", async () => {
    const d = desktop(on([{ ...IPHONE, hasResumed: false }]));
    await mount();
    const waiting = screen.getByText("Allowed, not connected yet.");
    expect(waiting.getAttribute("role")).toBe("status");
    expect(screen.getByRole("button", { name: "Revoke iphone" })).toBeTruthy();
    expect(screen.queryByText("Linked")).toBeNull();
    d.answer("remote_pairing_show", () =>
      on([{ ...IPHONE, hasResumed: true }]),
    );
    await d.broadcast(REMOTE_CONNECTIONS_EVENT, [
      { connection: 4, deviceId: IPHONE.id, label: "iphone" },
    ]);
    expect(screen.getByText("Linked").getAttribute("role")).toBe("status");
    await d.broadcast(REMOTE_CONNECTIONS_EVENT, []);
    expect(screen.getByText("Linked")).toBeTruthy();
  });

  it("Deny sends the answer and the code comes back, nothing paired", async () => {
    const d = desktop(on([], [], [ASKING]));
    d.answer("remote_pairing_decide", () => on([]));
    await mount();

    await click("Deny");

    expect({
      sent: d.calls("remote_pairing_decide"),
      qr: screen.queryByTestId("pairing-qr") !== null,
      paired: listed(),
    }).toEqual({
      sent: [{ id: ASKING.id, allow: false }],
      qr: true,
      paired: [],
    });
  });

  // With a phone paired the code sits behind "Pair another device", so a Deny
  // would leave nothing on screen to show it worked.
  it("Deny says it worked and shows the new code, even with a phone paired", async () => {
    const onLink = [{ connection: 1, deviceId: IPHONE.id, label: "iphone" }];
    const d = desktop(on([IPHONE], [], [ASKING]), onLink);
    d.answer("remote_pairing_decide", () => on([IPHONE]));
    await mount();

    const notice = screen.getByTestId("pairing-code-status");
    expect(notice.textContent).toBe("");
    await click("Deny");
    expect(screen.getByTestId("pairing-code-status")).toBe(notice);
    expect(notice.textContent).toBe("Denied. New code shown.");
    expect(screen.getByTestId("pairing-qr")).toBeTruthy();
    d.answer("remote_pairing_show", () => on([IPHONE], [], [ASKING]));
    await d.broadcast(REMOTE_PAIR_REQUESTS_EVENT, [ASKING]);

    expect(notice.textContent).toBe("");
  });

  it("a Deny that did not land claims nothing", async () => {
    const d = desktop(on([], [], [ASKING]));
    d.answer("remote_pairing_decide", () => {
      throw "Denied, but the code could not be replaced and still works. Turn Pairing off and on.";
    });
    await mount();

    await click("Deny");

    expect(screen.getByTestId("pairing-code-status").textContent).toBe("");
  });

  it("Pair another phone shows a fresh code", async () => {
    desktop(on([IPHONE]), [
      { connection: 1, deviceId: IPHONE.id, label: "iphone" },
    ]);
    await mount();
    const before = screen.queryByTestId("pairing-qr");

    await click("Pair another device");

    expect([before, screen.queryByTestId("pairing-qr") !== null]).toEqual([
      null,
      true,
    ]);
  });
});

describe("PairingPanel: paired phones", () => {
  it("marks which paired phones are on the link, and follows them live", async () => {
    const d = desktop(on(), [
      { connection: 3, deviceId: IPHONE.id, label: "iphone" },
    ]);
    await mount();
    const first = connected();

    await d.broadcast(REMOTE_CONNECTIONS_EVENT, [
      { connection: 4, deviceId: IPAD.id, label: "ipad" },
    ]);

    expect([first, connected()]).toEqual([
      [null, "Connected"],
      ["Connected", null],
    ]);
  });

  // The desktop's own half of the ruling: pause and revoke in BOTH apps.
  it("pauses the link from the connected phone's dot and resumes from the same place", async () => {
    const d = desktop(on(), [
      { connection: 3, deviceId: IPHONE.id, label: "iphone" },
    ]);
    await mount();

    await click("iphone connected");
    await click("Pause");
    const paused = [d.held(), screen.getByTestId("phone-link").textContent];

    await click("Devices paused");
    await click("Resume");

    expect({
      paused,
      resumed: d.held(),
      sent: d.calls("remote_set_paused"),
    }).toEqual({
      paused: [true, "Devices paused"],
      resumed: false,
      sent: [{ paused: true }, { paused: false }],
    });
  });

  it("lists every paired device with its label and fingerprint, and lists nothing when none is", async () => {
    desktop();
    await mount();
    const full = listed();
    const revokes = screen
      .getAllByRole("button", { name: /^Revoke / })
      .map((b) => b.getAttribute("aria-label"));
    cleanup();
    await clearDesktop();
    desktop(on([]));
    await mount();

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
    desktop(on([IPHONE], [gone]));
    await mount();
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
        "Something failed 3 times to prove it was that device.",
        "Scan the code again to pair it.",
      ],
      qr: true,
      detail: false,
      fingerprint: IPAD.fingerprint,
      paired: ["iphone"],
    });
  });

  // The ruling: a record of removed devices that cannot be read is shown
  // loudly here, never only logged; the setting and its error sit under
  // Details.
  it("says in red when the record of removed devices can't be read", async () => {
    const headline =
      "The list of removed devices can't be read. A device removed while it was off may not be told so.";
    desktop(
      on(
        [IPHONE],
        [],
        [],
        `${headline}\nsettings \`phone_link_removed\`: not a 64-hex device key: not-a-key`,
      ),
    );
    await mount();
    const alert = screen
      .getAllByRole("alert")
      .find((a) => a.textContent === headline);

    expect({
      tone: alert?.getAttribute("data-tone"),
      details: screen.getByTestId("problem-details").textContent,
    }).toEqual({
      tone: "error",
      details: expect.stringContaining("phone_link_removed"),
    });
  });

  it("says nothing about the record while it reads", async () => {
    desktop(on([IPHONE]));
    await mount();
    expect(
      screen
        .queryAllByRole("alert")
        .map((a) => a.textContent)
        .filter((t) => t?.includes("removed devices")),
    ).toEqual([]);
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
    desktop(on([held, IPHONE]));
    await mount();
    const surface = screen.getByTestId("pairing-device-fault");

    expect([
      faults(),
      surface.getAttribute("role"),
      surface.getAttribute("data-tone"),
    ]).toEqual([
      [
        [
          "You had devices held off.",
          "It reconnects by itself once Hylla is open on it.",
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
    desktop(on([held]));
    await mount();

    await click("Waiting for your device");
    await click("Pause");
    const during = faults();
    await click("Devices paused");
    await click("Resume");

    expect([during, faults()]).toEqual([
      [
        [
          "Devices are held off right now.",
          "Choose Resume to let this device back on.",
          LAST_TRIED,
        ],
      ],
      [
        [
          "You had devices held off.",
          "It reconnects by itself once Hylla is open on it.",
          LAST_TRIED,
        ],
      ],
    ]);
  });

  it("revokes only the chosen device and shows the list the backend returns", async () => {
    const d = desktop();
    d.answer("remote_device_revoke", () => on([IPHONE]));
    await mount();

    await click("Revoke ipad");

    expect({
      calls: d.calls("remote_device_revoke"),
      rotated: d.calls("remote_link_rotate").length,
      list: listed().map((x) => x.label),
      alert: screen.queryByRole("alert"),
    }).toEqual({
      calls: [{ id: IPAD.id }],
      rotated: 0,
      list: ["iphone"],
      alert: null,
    });
  });

  it("a failed revoke renders an alert and keeps the list", async () => {
    const d = desktop();
    d.answer("remote_device_revoke", () => {
      throw `no enrolled device has id ${IPAD.id}`;
    });
    await mount();

    await click("Revoke ipad");
    const alert = screen.getByRole("alert");

    expect({
      alert: alert.textContent,
      tone: alert.getAttribute("data-tone"),
      list: listed().map((x) => x.label),
    }).toEqual({
      alert: `no enrolled device has id ${IPAD.id}`,
      tone: "error",
      list: ["ipad", "iphone"],
    });
  });
});

describe("PairingPanel: More settings", () => {
  it("rotates the key only after the confirm step, and cancel rotates nothing", async () => {
    const d = desktop();
    d.answer("remote_link_rotate", () => on([]));
    await mount();

    await openMore();
    await click("Rotate key (unpair every device)");
    const asked = screen.getByTestId("pairing-rotate-confirm").textContent;
    const afterAsk = d.calls("remote_link_rotate").length;
    await click("Cancel");
    const cancelled = {
      calls: d.calls("remote_link_rotate").length,
      prompt: screen.queryByTestId("pairing-rotate-confirm"),
    };
    await openMore();
    await click("Rotate key (unpair every device)");
    await click("Rotate key");

    expect({
      asked: asked?.includes("Every paired device"),
      afterAsk,
      cancelled,
      calls: d.calls("remote_link_rotate"),
      list: listed(),
      prompt: screen.queryByTestId("pairing-rotate-confirm"),
    }).toEqual({
      asked: true,
      afterAsk: 0,
      cancelled: { calls: 0, prompt: null },
      calls: [{}],
      list: [],
      prompt: null,
    });
  });

  it("a failed rotation renders an alert", async () => {
    const d = desktop();
    d.answer("remote_link_rotate", () => {
      throw "key rotation did not land";
    });
    await mount();

    await openMore();
    await click("Rotate key (unpair every device)");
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
    const d = desktop(on(), [], {
      remote_link_settings_show: () =>
        settingsView({
          settings: row,
          listening,
          problem: listening ? null : cant,
          shipped: { ...row, enabled: false, listen: null },
        }),
      remote_link_settings_save: NEVER,
      remote_link_addresses: () => [],
    });
    d.answer("remote_pairing_show", () => {
      throw cant;
    });
    await mount();
    const shown = screen
      .queryAllByText(cant)
      .map((n) => n.getAttribute("data-testid"));

    listening = true;
    d.answer("remote_pairing_show", () => on());
    await d.broadcast(REMOTE_FAULT_EVENT, null);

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
    let answer: (v: PhoneLinkSettingsView) => void = () => {};
    desktop(on(), [], {
      ...QUIET_SETTINGS,
      remote_link_settings_show: () =>
        new Promise((resolve) => {
          answer = resolve;
        }),
    });
    await mount();
    const before = screen.queryByTestId("phone-link");

    await act(async () => {
      answer(settingsView());
    });
    const name = screen
      .getByTestId("phone-link")
      .querySelector("button")
      ?.getAttribute("aria-label");

    expect({ before, name }).toEqual({
      before: null,
      name: "Waiting for your device",
    });
  });

  it("the header dot is green only while Pairing listens", async () => {
    let row = { ...LISTENING_ROW, enabled: false };
    let listening = false;
    const d = desktop(OFF, [], {
      remote_link_settings_show: () =>
        settingsView({
          settings: row,
          listening,
          problem: row.enabled && !listening ? "Can't listen." : null,
        }),
      remote_link_settings_save: NEVER,
      remote_link_addresses: () => [],
    });
    await mount();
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
    await d.broadcast(REMOTE_FAULT_EVENT, "Can't listen.");
    const failing = dot();

    listening = true;
    await d.broadcast(REMOTE_FAULT_EVENT, null);

    expect({ off, failing, on: dot() }).toEqual({
      off: { name: "Pairing off", tone: "off" },
      failing: { name: "Pairing error", tone: "fault" },
      on: { name: "Waiting for your device", tone: "off" },
    });
  });

  it("shows a fault the backend pushes, then the fresh code once it clears", async () => {
    const d = desktop(on([]));
    await mount();

    await d.broadcast(REMOTE_FAULT_EVENT, "remote link file x is unreadable");
    const alert = screen.queryByRole("alert");
    const codeDuringFault = screen.queryByTestId("pairing-qr");

    await d.broadcast(REMOTE_FAULT_EVENT, null);

    expect({
      alert: alert?.textContent,
      tone: alert?.getAttribute("data-tone"),
      codeDuringFault,
      shows: d.calls("remote_pairing_show").length,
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

  /** The row as the backend keeps it: a save is what the next read answers. */
  function saving(commands: string[]) {
    let row = { ...LISTENING_ROW, commands };
    const view = () =>
      settingsView({ settings: row, fullAppCommands: FULL_APP });
    return {
      answers: {
        remote_link_settings_show: () => view(),
        remote_link_settings_save: ({ settings }) => {
          row = settings as typeof row;
          return view();
        },
        remote_link_addresses: () => [],
      } satisfies Record<string, Answer>,
      commands: () => row.commands,
    };
  }

  async function allowWith(settings: Record<string, Answer>) {
    const d = desktop(on([], [], [ASKING]), [], settings);
    d.answer("remote_pairing_decide", () =>
      on([{ ...IPHONE, label: ASKING.label }]),
    );
    await mount();
    await click("Allow");
    return d;
  }

  it("asks right then whether it may use the whole app, and Allow saves that", async () => {
    const settings = saving([]);
    await allowWith(settings.answers);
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
    const d = await allowWith(saving([]).answers);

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
      saves: d.calls("remote_link_settings_save").length,
      open: foldOpen(screen.getByTestId("pairing-more")),
      focused: document.activeElement,
    }).toEqual({
      saves: 0,
      open: true,
      focused: screen.getByTestId("phone-link-commands"),
    });
  });

  it("a phone that may already start something is not asked", async () => {
    await allowWith(saving(["pty_open"]).answers);
    expect(screen.queryByTestId("phone-scope-ask")).toBe(null);
  });

  it("a row that cannot be read after Allow says why and still asks", async () => {
    await allowWith({
      ...saving([]).answers,
      remote_link_settings_show: () => {
        throw "settings.db is locked";
      },
    });

    expect({
      asked: screen.queryByTestId("phone-scope-ask") !== null,
      alerts: screen
        .queryAllByRole("alert")
        .map((a) => a.textContent)
        .filter((t) => t?.startsWith("Couldn't read")),
    }).toEqual({
      asked: true,
      alerts: ["Couldn't read what the device may start."],
    });
  });
});

describe("PairingPanel: the networks a device connects on", () => {
  /** The desktop with `rows` answering routes, and nothing paired yet. */
  function withRoutes(
    view: PairingView,
    rows = routesRow(),
  ): { d: PairingDesktop; rows: ReturnType<typeof routesRow> } {
    const d = desktop(view, [], { ...QUIET_SETTINGS, ...rows.answers });
    return { d, rows };
  }

  const radio = (scope: HTMLElement, name: RegExp) =>
    within(scope).getByRole("radio", { name });

  it("offers Wi-Fi and Tailscale by default, home Wi-Fi first, and says what that does", async () => {
    withRoutes(on([]));
    await mount();

    const choice = await screen.findByTestId("pairing-next-routes");
    expect(
      within(choice)
        .getAllByRole("radio")
        .map((r) => [r.getAttribute("aria-checked"), r.id.split("-").pop()]),
    ).toEqual([
      ["true", "both"],
      ["false", "lan"],
      ["false", "tailscale"],
    ]);
    expect(choice.textContent).toContain(
      "Connects on your Wi-Fi at home, through Tailscale when you're away.",
    );
    // The choice sits above the code it decides.
    const qr = screen.getByTestId("pairing-qr");
    expect(
      choice.compareDocumentPosition(qr) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
  });

  it("picking one network saves it for the next device and shows the code again", async () => {
    const { d, rows } = withRoutes(on([]));
    await mount();
    const choice = await screen.findByTestId("pairing-next-routes");
    const shownBefore = d.calls("remote_pairing_show").length;

    await act(async () => {
      fireEvent.click(radio(choice, /tailscale only/i));
    });

    expect(rows.row()).toEqual({ next: ["tailscale"], devices: {} });
    expect(d.calls("remote_pairing_show").length).toBeGreaterThan(shownBefore);
    expect(screen.getByTestId("pairing-next-routes").textContent).toContain(
      "Connects through Tailscale, at home and away.",
    );
    expect(d.refused()).toEqual([]);
  });

  it("falls back to the HTTP image if a network change rules out the selected Camera code", async () => {
    const rows = routesRow();
    desktop(on([]), [], {
      ...QUIET_SETTINGS,
      ...rows.answers,
      remote_pairing_show: () =>
        rows.row().next.length === 1
          ? on([], [], [], null, { kind: "address" })
          : on([]),
    });
    await mount();
    const instructions = screen.getByTestId("scan-instructions");
    fireEvent.click(screen.getByRole("radio", { name: /Scan with Camera/ }));
    expect(
      screen.getByRole("img", { name: /iPhone or iPad Camera/ }),
    ).toBeTruthy();
    await act(async () => {
      fireEvent.click(
        radio(screen.getByTestId("pairing-next-routes"), /tailscale only/i),
      );
    });
    expect(await screen.findByText(/Camera is unavailable/)).toBeTruthy();
    expect(
      screen
        .getByRole("img", { name: "Pairing QR code for Hylla’s scanner" })
        .getAttribute("src"),
    ).toBe(`data:image/svg+xml;charset=utf-8,${encodeURIComponent(QR_SVG)}`);
    expect(screen.getByTestId("scan-instructions")).toBe(instructions);
    expect(instructions.textContent).toMatch(
      /Camera is unavailable.*open Hylla/,
    );
    await act(async () => {
      fireEvent.click(
        radio(
          screen.getByTestId("pairing-next-routes"),
          /Wi-Fi and Tailscale/i,
        ),
      );
    });
    expect(
      screen.getByRole("radio", { name: /Scan in Hylla/, checked: true }),
    ).toBeTruthy();
    expect(instructions.textContent).not.toContain("Camera is unavailable");
  });

  it("a picked network this computer is not on says so, in words", async () => {
    withRoutes(
      on([]),
      routesRow({ ...ROUTES_SHIPPED, onThisComputer: ["lan"] }),
    );
    await mount();
    const choice = await screen.findByTestId("pairing-next-routes");
    expect(choice.textContent).toContain(
      "Tailscale isn't running on this computer right now.",
    );
  });

  it("each paired device keeps its own networks, and changing one changes only it", async () => {
    const { rows } = withRoutes(
      on([
        { ...IPAD, routes: ["lan", "tailscale"] },
        { ...IPHONE, routes: ["tailscale"] },
      ]),
      routesRow({
        ...ROUTES_SHIPPED,
        routes: {
          next: ["lan", "tailscale"],
          devices: {
            [IPAD.id]: ["lan", "tailscale"],
            [IPHONE.id]: ["tailscale"],
          },
        },
      }),
    );
    await mount();
    const folds = await screen.findAllByTestId("pairing-device-routes");
    expect(folds.map((f) => f.textContent?.split("Networks for")[0])).toEqual([
      expect.stringContaining("Connects on: Wi-Fi and Tailscale"),
      expect.stringContaining("Connects on: Tailscale only"),
    ]);

    const iphoneRow = screen.getAllByTestId("pairing-device")[1];
    await act(async () => {
      fireEvent.click(within(iphoneRow).getByText(/^Connects on:/));
    });
    expect(
      foldOpen(within(iphoneRow).getByTestId("pairing-device-routes")),
    ).toBe(true);
    const iphone = within(iphoneRow).getByTestId("pairing-device-route-choice");
    await act(async () => {
      fireEvent.click(radio(iphone, /home wi-fi only/i));
    });

    expect(rows.row().devices).toEqual({
      [IPAD.id]: ["lan", "tailscale"],
      [IPHONE.id]: ["lan"],
    });
  });

  it("a refused save says why and keeps what was there", async () => {
    const rows = routesRow();
    const { d } = withRoutes(on([]), rows);
    d.answer("remote_link_routes_save", () => {
      throw { errors: ["The network choices for pairing can't be read."] };
    });
    await mount();
    const choice = await screen.findByTestId("pairing-next-routes");
    await act(async () => {
      fireEvent.click(radio(choice, /home wi-fi only/i));
    });
    expect(
      screen
        .getAllByRole("alert")
        .some((a) =>
          a.textContent?.includes(
            "The network choices for pairing can't be read.",
          ),
        ),
    ).toBe(true);
    expect(rows.row().next).toEqual(["lan", "tailscale"]);
  });
});
