// @vitest-environment jsdom

/**
 * The accessibility tier HOSTED CI RUNS (RULE ZERO §2): the settings window's
 * tab strip, every pairing screen, and the phone's own screens, through
 * axe-core in jsdom. `frontend-unit` runs this file on every push, and so does
 * the pre-push hook; the Playwright specs (`tests/e2e/a11y-*.spec.ts`) run only
 * in the §2.1 gate.
 *
 * WHAT THIS TIER CAN JUDGE: names, roles, ARIA wiring, labels, landmarks,
 * lists — markup. WHAT IT CANNOT: contrast, target size and focus rendering
 * need layout and paint, which jsdom has none of; those rules are switched off
 * here BY NAME and judged by the Playwright specs in a real browser.
 */

import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import type * as React from "react";
import {
  afterAll,
  afterEach,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import {
  PairApproval,
  type PairApprovalClient,
} from "@/features/pairing/PairApproval";
import {
  type PairedDevice,
  type PairingClient,
  PairingPanel,
  type PairingView,
  type PairRequest,
} from "@/features/pairing/PairingPanel";
import type {
  PhoneLinkSettingsClient,
  PhoneLinkSettingsView,
} from "@/features/pairing/PhoneLinkSettings";
import { LockScreen } from "@/mobile/LockScreen";
import { PairScreen } from "@/mobile/PairScreen";
import { judge } from "./a11y.test-support";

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

vi.mock("@tauri-apps/api/webviewWindow", () => ({
  getCurrentWebviewWindow: () => ({ listen: () => new Promise(() => {}) }),
}));

/**
 * Each section is its own surface with its own tests; this judges the shell
 * that frames them, so each section stands in as one plain line. Mocked only
 * for the dynamic import below, so the pairing screens further down are real.
 */
const SECTIONS = [
  ["@/settings/sections/AboutSection", "AboutSection"],
  ["@/settings/sections/AgentsSection", "AgentsSection"],
  ["@/settings/sections/EditorSection", "EditorSection"],
  ["@/settings/sections/GeneralSection", "GeneralSection"],
  ["@/settings/sections/HarnessSection", "HarnessSection"],
  ["@/settings/sections/ModelsSection", "ModelsSection"],
  ["@/settings/sections/ShortcutsSection", "ShortcutsSection"],
  ["@/settings/sections/ThemesSection", "ThemesSection"],
  ["@/settings/sections/TrustedFoldersSection", "TrustedFoldersSection"],
  ["@/settings/sections/PromptTemplatesSection", "PromptTemplatesSection"],
  ["@/features/pairing/PairingPanel", "PairingPanel"],
] as const;

async function settingsApp() {
  vi.resetModules();
  for (const [path, name] of SECTIONS) {
    vi.doMock(path, () => ({ [name]: () => <p>{name} body</p> }));
  }
  // The shell applies the font settings, so it reads real default values.
  const { DEFAULT_PREFERENCES } = await import("@/modules/settings/store");
  vi.doMock("@/modules/settings/preferences", () => ({
    usePreferencesStore: (select: (s: object) => unknown) =>
      select({ ...DEFAULT_PREFERENCES, hydrated: true, init: async () => {} }),
  }));
  vi.doMock("@/settings/components/ShippedDefaultsNotice", () => ({
    ShippedDefaultsNotice: () => null,
  }));
  return (await import("@/settings/SettingsApp")).SettingsApp;
}

/** Kept until the shell's tests end: the Prompts tab imports its section lazily. */
function unmockSections(): void {
  for (const [path] of SECTIONS) vi.doUnmock(path);
  vi.doUnmock("@/modules/settings/preferences");
  vi.doUnmock("@/settings/components/ShippedDefaultsNotice");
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

// One axe pass per tab: well past the 5s default on a loaded machine.
describe("settings window shell", { timeout: 60_000 }, () => {
  afterAll(unmockSections);

  for (const [embedded, mode] of [
    [false, "development"],
    [true, "development"],
    // The phone opens settings in-app, never as a window.
    [true, "mobile"],
  ] as const) {
    it(`${embedded ? "sheet" : "window"} (${mode} build): every tab and its panel pass axe`, async () => {
      vi.stubEnv("MODE", mode);
      const SettingsApp = await settingsApp();
      const { container } = render(<SettingsApp embedded={embedded} />);
      const labels = screen.getAllByRole("tab").map((t) => t.textContent ?? "");
      expect(labels.length).toBeGreaterThan(5);
      for (const label of labels) {
        fireEvent.mouseDown(screen.getByRole("tab", { name: label }));
        await vi.waitFor(() =>
          expect(screen.getByRole("tabpanel").textContent).toMatch(/ body$/),
        );
        expectTabsWired();
        await judge(container);
      }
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
};
const BUSY: PairingView = {
  ...ON,
  devices: [PHONE],
  autoRevoked: [{ label: "Old iPad", fingerprint: FP, failures: 5 }],
  requests: [ASKING],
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

function settingsClient(view: PhoneLinkSettingsView): PhoneLinkSettingsClient {
  return {
    settings: async () => view,
    saveSettings: () => new Promise(() => {}),
    addresses: async () => [
      { kind: "tailscale", ip: "100.101.102.103", take: true },
      { kind: "lan", ip: "192.168.1.20", take: true },
    ],
  };
}

function pairingClient(view: PairingView): PairingClient {
  const quiet = async () => () => {};
  return {
    show: async () => view,
    revokeDevice: async () => view,
    rotate: async () => view,
    decide: async () => view,
    onFault: quiet,
    onRequests: quiet,
    showing: async () => {},
    connections: async () => [],
    onConnections: quiet,
    paused: async () => false,
    onPaused: quiet,
    setPaused: async (p) => p,
  };
}

describe("pairing screens", () => {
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
      const { container } = render(
        <PairingPanel
          client={pairingClient(pairing)}
          settingsClient={settingsClient(link)}
          copy={async () => {}}
        />,
      );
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
      const client: PairApprovalClient = {
        waiting: async () => asking,
        onChange: async () => () => {},
        decide: async () => {},
        alert: async () => {},
        focused: () => true,
        answeredIn: async () => ({ panel: false, focused: true }),
        onFocus: () => () => {},
      };
      render(<PairApproval client={client} />);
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
