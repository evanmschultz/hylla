// @vitest-environment jsdom

import { usePreferencesStore } from "@/modules/settings/preferences";
import { REPLAY_RING_KEY } from "@/modules/settings/replayRing";
import { loadPreferences } from "@/modules/settings/store";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import { ReplayRingSetting } from "./ReplayRingSetting";
import { type Disk, settingsHost } from "./settingsHost.test-support";

// The row, the preferences and the settings store run for real; only the
// desktop answers, through Tauri's own IPC mock, holding its settings rows.
// Installed before any module loads: some ask the host as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("settings");
  mocks.mockIPC(() => null);
});

let disk: Disk;
/** Why the desktop refuses a settings write, while it does. */
let refuse: string | null;

beforeAll(() => {
  Element.prototype.scrollIntoView = () => {};
  Element.prototype.hasPointerCapture = () => false;
});

beforeEach(() => {
  refuse = null;
  disk = { desktop: {}, files: {} };
  settingsHost(
    {
      hylla_app_store_set: ({ key, value }) => {
        if (refuse !== null) throw refuse;
        disk.desktop[key as string] = value;
        return null;
      },
    },
    disk,
  );
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.restoreAllMocks();
});

/** The preferences as the desktop reads them from rows holding `stored`. */
async function desktopHolding(stored: Record<string, unknown>) {
  Object.assign(disk.desktop, stored);
  usePreferencesStore.setState(await loadPreferences());
}

function open() {
  fireEvent.keyDown(screen.getByRole("combobox", { name: "Kept for reload" }), {
    key: "ArrowDown",
  });
  return within(screen.getByRole("listbox")).getAllByRole("option");
}

describe("kept for reload", () => {
  it("offers sizes in short words and stores the one picked", async () => {
    await desktopHolding({});
    render(<ReplayRingSetting />);
    const options = open();
    expect(options.map((o) => o.textContent)).toEqual([
      "256 KB",
      "1 MB",
      "4 MB",
      "16 MB",
    ]);
    await act(async () => {
      fireEvent.click(options[2]);
    });
    // Read back as the next launch reads it.
    expect((await loadPreferences()).terminalReplayRingBytes).toBe(
      4 * 1024 * 1024,
    );
  });

  it("a hand-edited size stays in the list", async () => {
    await desktopHolding({ [REPLAY_RING_KEY]: 512 * 1024 });
    render(<ReplayRingSetting />);
    expect(open().map((o) => o.textContent)).toContain("512 KB");
  });

  it("a stored size no terminal can open with is shown as an alert", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    await desktopHolding({ [REPLAY_RING_KEY]: -1 });
    render(<ReplayRingSetting />);
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain(`${REPLAY_RING_KEY} is -1`);
    expect(alert.textContent).toContain("Using 1 MB until you pick one.");
  });

  it("a refused save is said, never dropped", async () => {
    await desktopHolding({});
    refuse = "refused.";
    render(<ReplayRingSetting />);
    fireEvent.click(open()[0]);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe("Not saved. refused.");
  });
});
