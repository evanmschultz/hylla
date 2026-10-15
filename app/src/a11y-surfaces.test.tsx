// @vitest-environment jsdom

/**
 * The accessibility tier HOSTED CI RUNS (RULE ZERO §2): the settings window's
 * tab strip, every pairing screen, and the phone's own screens, through
 * axe-core in jsdom. `frontend-unit` runs this file on every push, and so does
 * the §2.1 gate; the Playwright specs (`tests/e2e/a11y-*.spec.ts`) run only
 * in the §2.1 gate.
 *
 * WHAT THIS TIER CAN JUDGE: names, roles, ARIA wiring, labels, landmarks,
 * lists — markup. WHAT IT CANNOT: contrast, target size and focus rendering
 * need layout and paint, which jsdom has none of; those rules are switched off
 * here BY NAME and judged by the Playwright specs in a real browser.
 */

import {
  clearDesktop,
  NEVER,
  pairingDesktop,
} from "@/features/pairing/desktop.test-support";
import { PairApproval } from "@/features/pairing/PairApproval";
import {
  type PairedDevice,
  PairingPanel,
  type PairingView,
  type PairRequest,
} from "@/features/pairing/PairingPanel";
import type { PhoneLinkSettingsView } from "@/features/pairing/PhoneLinkSettings";
import { LockScreen } from "@/mobile/LockScreen";
import { PairScreen } from "@/mobile/PairScreen";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import type * as React from "react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import { judge } from "./a11y.test-support";
import { settingsHost } from "./settings/sections/settingsHost.test-support";

// jsdom has no ResizeObserver; WKWebView does, and the phone build watches its
// iOS text size with one.
vi.hoisted(() => {
  (globalThis as Record<string, unknown>).ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

afterEach(() => {
  cleanup();
  vi.unstubAllEnvs();
});

describe("the instrument", () => {
  // A scanner nobody has watched fail might be checking nothing.
  it("fires on a nameless button and clears once it is named", async () => {
    const { container, rerender } = render(<button type="button" />);
    await expect(judge(container)).rejects.toThrow(/"button-name: button/);
    rerender(<button type="button">Named</button>);
    await judge(container);
  });

  it("fires on a field named only by its placeholder or title, and clears once labelled", async () => {
    const { container, rerender } = render(
      <main>
        <input placeholder="Name" />
        <textarea title="Notes" />
      </main>,
    );
    await expect(judge(container)).rejects.toThrow(
      /"unlabelled": \[\s*"input \\"Name\\"",\s*"textarea \\"Notes\\""/,
    );
    rerender(
      <main>
        <label>
          Name <input placeholder="Name" />
        </label>
        <span id="notes">Notes</span>
        <textarea aria-labelledby="notes" title="Notes" />
      </main>,
    );
    await judge(container);
  });
});

// ---------------------------------------------------------------- settings

/**
 * The whole settings app as the build draws it, every section real, on a
 * desktop with nothing declared: the shell and each panel it frames are
 * judged together, as a reader meets them. Loaded fresh, because the tabs a
 * build shows are fixed as the modules load.
 */
async function settingsApp() {
  vi.resetModules();
  const { ThemeProvider } = await import("@/modules/theme");
  const { SettingsApp } = await import("@/settings/SettingsApp");
  return (props: { embedded: boolean }) => (
    <ThemeProvider>
      <SettingsApp {...props} />
    </ThemeProvider>
  );
}

/** The open panel has drawn its section, not a loading line. */
function expectPanelDrawn(): void {
  const panel = screen.getByRole("tabpanel");
  const loading = [...panel.querySelectorAll('[role="status"]')].filter((s) =>
    /^Loading/.test(s.textContent ?? ""),
  );
  expect(loading.map((s) => s.textContent)).toEqual([]);
  expect(panel.textContent?.trim()).not.toBe("");
}

/** Every tab controls a panel that exists, named by the tab showing. */
function expectTabsWired(): void {
  const tabs = screen.getAllByRole("tab");
  const panel = screen.getByRole("tabpanel");
  const selected = tabs.filter(
    (t) => t.getAttribute("aria-selected") === "true",
  );
  expect({
    everyTabControlsThePanel: tabs.every(
      (t) => t.getAttribute("aria-controls") === panel.id,
    ),
    panelNamedBySelected: panel.getAttribute("aria-labelledby"),
    selected: selected.length,
  }).toEqual({
    everyTabControlsThePanel: true,
    panelNamedBySelected: selected[0]?.id,
    selected: 1,
  });
}

// One axe pass per real section: well past the 5s default on a loaded machine.
describe("settings window shell", { timeout: 120_000 }, () => {
  beforeAll(() => {
    // jsdom lacks these; Radix Select and Slider call them.
    Element.prototype.scrollIntoView ??= () => {};
    Element.prototype.hasPointerCapture ??= () => false;
  });
  // Unmounted first, so each listener's unlisten reaches the desktop.
  afterEach(async () => {
    cleanup();
    await clearDesktop();
  });

  for (const [embedded, mode] of [
    [false, "development"],
    [true, "development"],
    // The phone opens settings in-app, never as a window.
    [true, "mobile"],
  ] as const) {
    it(`${embedded ? "sheet" : "window"} (${mode} build): every tab and its panel pass axe`, async () => {
      vi.stubEnv("MODE", mode);
      const host = settingsHost({}, undefined, embedded ? "main" : "settings");
      const SettingsApp = await settingsApp();
      const { container } = render(<SettingsApp embedded={embedded} />);
      const labels = screen.getAllByRole("tab").map((t) => t.textContent ?? "");
      expect(labels.length).toBeGreaterThan(5);
      for (const label of labels) {
        fireEvent.mouseDown(screen.getByRole("tab", { name: label }));
        await vi.waitFor(expectPanelDrawn);
        // The section's own reads land before axe walks it.
        await act(async () => {
          await new Promise((r) => setTimeout(r, 0));
        });
        expectTabsWired();
        await judge(container).catch((e: Error) => {
          throw new Error(`the ${label} tab: ${e.message}`);
        });
      }
      expect(host.desktop.refused()).toEqual([]);
    });
  }
});

// ----------------------------------------------------------------- pairing

const FP = "SHA256:q8V0cM1n4sZr6xYw2kLp9TtUe3HfGjB7aD5oRiNm0Qs";
const QR =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 21 21"><path d="M0 0h7v7H0z"/></svg>';
const PHONE: PairedDevice = {
  id: "dev-1",
  label: "Work iPhone",
  enrolledAt: 1_790_000_000,
  expiresAt: 1_792_592_000,
  fingerprint: FP,
  lastFault: { kind: "wrongKey", atUnix: 1_790_000_100 },
};
const ASKING: PairRequest = {
  id: "req-1",
  label: "iPhone 17",
  fingerprint: FP,
  code: "4829",
};
const ON: PairingView = {
  state: "on",
  link: "http://100.101.102.103:47823/pair#v=2&o=offer",
  qrSvg: QR,
  expiresAtUnix: 1_900_000_000,
  fingerprint: FP,
  devices: [],
  autoRevoked: [],
  requests: [],
  removedProblem: null,
};
const BUSY: PairingView = {
  ...ON,
  devices: [PHONE],
  autoRevoked: [{ label: "Old iPad", fingerprint: FP, failures: 5 }],
  requests: [ASKING],
  removedProblem:
    "The list of removed devices can't be read. A device removed while it was off may not be told so.\nsettings `phone_link_removed`: not a 64-hex device key",
};
const OFF: PairingView = { state: "off" };

const ROW = {
  enabled: true,
  listen: "100.101.102.103:47823",
  commands: [],
  tuning: {},
};
const VIEW: PhoneLinkSettingsView = {
  settings: ROW,
  unreadable: null,
  listening: true,
  stopped: false,
  problem: null,
  shipped: { ...ROW, enabled: false, listen: null },
  fullAppCommands: ["pty_spawn"],
  missingShipped: [],
  suggestedPort: 47823,
  alwaysAllowed: [],
};

/**
 * The desktop behind the real pairing clients: `pairing` for every pairing
 * read and action, `link` for the phone link row, which never saves here.
 */
function pairingScreens(pairing: PairingView, link: PhoneLinkSettingsView) {
  return pairingDesktop({
    remote_pairing_show: () => pairing,
    remote_device_revoke: () => pairing,
    remote_link_rotate: () => pairing,
    remote_pairing_decide: () => pairing,
    remote_link_settings_show: () => link,
    remote_link_settings_save: NEVER,
    remote_link_addresses: () => [
      { kind: "tailscale", ip: "100.101.102.103", take: true },
      { kind: "lan", ip: "192.168.1.20", take: true },
    ],
  });
}

describe("pairing screens", () => {
  // Unmounted first, so each listener's unlisten reaches the desktop.
  afterEach(async () => {
    cleanup();
    await clearDesktop();
    vi.restoreAllMocks();
  });

  for (const [name, pairing, link] of [
    ["link off", OFF, { ...VIEW, settings: null, listening: false }],
    ["code shown", ON, VIEW],
    ["phone asking, phone with a fault, phone unpaired by Hylla", BUSY, VIEW],
    [
      "link failed to start",
      OFF,
      {
        ...VIEW,
        listening: false,
        problem: "Couldn't listen on that address.\nos error 49",
      },
    ],
  ] as const) {
    it(`${name}: passes axe with More settings open`, async () => {
      pairingScreens(pairing, link);
      const { container } = render(<PairingPanel />);
      fireEvent.click(await screen.findByText("More settings"));
      await act(async () => {});
      await judge(container);
    });
  }

  for (const asking of [
    [ASKING],
    [ASKING, { ...ASKING, id: "req-2", code: "1177" }],
  ]) {
    it(`the Allow/Deny prompt passes axe with ${asking.length} phone(s) waiting`, async () => {
      pairingDesktop({
        remote_pair_requests: () => asking,
        remote_pair_answered_in: () => ({ panel: false, focused: true }),
      });
      vi.spyOn(document, "hasFocus").mockReturnValue(true);
      render(<PairApproval />);
      // Portalled, and modal: the page behind it is hidden from assistive
      // tech, so the dialog is the whole surface a reader meets.
      await judge(await screen.findByTestId("pair-approval"));
    });
  }
});

// ------------------------------------------------------------------- phone

const camera = {
  scan: () => new Promise<string>(() => {}),
  blocked: async () => false,
  openSettings: async () => {},
};

describe("phone screens", () => {
  beforeEach(() => {
    vi.stubEnv("MODE", "mobile");
  });

  function pairScreen(
    props: Partial<React.ComponentProps<typeof PairScreen>> = {},
  ) {
    return render(
      <PairScreen
        onPair={() => new Promise(() => {})}
        onCancel={() => {}}
        error={null}
        scanner={camera}
        {...props}
      />,
    );
  }

  it("pair screen, More open, passes axe", async () => {
    const { container } = pairScreen();
    fireEvent.click(screen.getByText("More"));
    await judge(container);
  });

  it("pair screen with a refusal passes axe", async () => {
    const { container } = pairScreen({ error: "That code no longer works." });
    await judge(container);
  });

  for (const matchCode of [null, "4829"]) {
    it(`pair screen waiting (${matchCode ?? "connecting"}) passes axe`, async () => {
      const { container } = pairScreen({ matchCode });
      fireEvent.click(screen.getByText("More"));
      fireEvent.change(
        screen.getByLabelText("No camera? Paste the pairing link"),
        { target: { value: "http://100.101.102.103:47823/pair#v=2&o=offer" } },
      );
      fireEvent.click(screen.getByRole("button", { name: "Pair" }));
      await screen.findByRole("button", { name: "Cancel" });
      await judge(container);
    });
  }

  for (const error of [null, "Face ID was cancelled."]) {
    it(`lock screen ${error ? "after a failed unlock" : "at launch"} passes axe`, async () => {
      const { container } = render(
        <LockScreen
          host="100.101.102.103:47823"
          error={error}
          busy={false}
          onUnlock={() => {}}
        />,
      );
      await judge(container);
    });
  }
});
