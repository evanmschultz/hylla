// @vitest-environment jsdom

import { usePreferencesStore } from "@/modules/settings/preferences";
import { loadPreferences } from "@/modules/settings/store";
import { UPDATE_KEYS } from "@/modules/settings/updates";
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
import { type Disk, settingsHost } from "./settingsHost.test-support";
import { UpdatesSettings } from "./UpdatesSettings";

// The pane, the preferences and the settings store run for real; only the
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

/** The options of the select named `name`, once its list is open. */
async function open(name: string) {
  fireEvent.keyDown(screen.getByRole("combobox", { name }), {
    key: "ArrowDown",
  });
  return within(await screen.findByRole("listbox")).getAllByRole("option");
}

describe("updates settings", () => {
  it("offers every declared value, in short words", async () => {
    await desktopHolding({});
    render(<UpdatesSettings />);
    expect((await open("Get updates")).map((o) => o.textContent)).toEqual([
      "Install for me",
      "Ask me first",
      "Only when I check",
      "Never check",
    ]);
    cleanup();
    render(<UpdatesSettings />);
    expect((await open("Channel")).map((o) => o.textContent)).toEqual([
      "Stable",
      "Beta",
      "Dev",
    ]);
    cleanup();
    render(<UpdatesSettings />);
    expect((await open("Restart to update")).map((o) => o.textContent)).toEqual(
      ["Right away", "When I quit", "When no command runs"],
    );
  });

  it("picking one stores it", async () => {
    await desktopHolding({});
    render(<UpdatesSettings />);
    const options = await open("Restart to update");
    await act(async () => {
      fireEvent.click(options[2]);
    });
    // Read back as the next launch reads it.
    expect((await loadPreferences()).updateApply).toBe("when_idle");
  });

  it("a refused save is said in the pane, never dropped", async () => {
    await desktopHolding({});
    refuse = "updates.mode is 7.";
    render(<UpdatesSettings />);
    fireEvent.click((await open("Get updates"))[0]);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe("Not saved. updates.mode is 7.");
  });

  it("a stored value Hylla does not know is shown as an alert", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    await desktopHolding({ [UPDATE_KEYS.updateMode]: "nightly" });
    render(<UpdatesSettings />);
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain('updates.mode is "nightly"');
    expect(alert.textContent).toContain(
      "Using “Ask me first” until you pick one.",
    );
  });
});
