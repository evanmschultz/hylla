// @vitest-environment jsdom

import { PHONE_TEXT_SIZE_MAX_KEY } from "@/modules/settings/phoneTextSizeMax";
import { usePreferencesStore } from "@/modules/settings/preferences";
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
import { PhoneTextSizeMaxSetting } from "./PhoneTextSizeMaxSetting";
import {
  type Call,
  type Disk,
  settingsHost,
} from "./settingsHost.test-support";

// The row, the preferences and the settings store run for real, as the phone
// builds them: the store keeps its settings in the phone's own file. Only the
// native side answers, through Tauri's own IPC mock. Installed before any
// module loads: the store picks its file as it loads.
await vi.hoisted(async () => {
  vi.stubEnv("MODE", "mobile");
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null);
});

/** The phone's settings file. */
const FILE = "hylla-settings.json";

let calls: Call[];
let disk: Disk;
/** Why the phone's store refuses a write, while it does. */
let refuse: string | null;

beforeAll(() => {
  Element.prototype.scrollIntoView = () => {};
  Element.prototype.hasPointerCapture = () => false;
});

beforeEach(() => {
  refuse = null;
  disk = { desktop: {}, files: {} };
  ({ calls } = settingsHost(
    {
      // The phone's settings are its one store here.
      "plugin:store|set": ({ key, value }) => {
        if (refuse !== null) throw refuse;
        disk.files[FILE] ??= {};
        disk.files[FILE][key as string] = value;
        return null;
      },
    },
    disk,
    "main",
  ));
});

/** Every value the phone's store wrote under the largest text size. */
const sizeWrites = () =>
  calls
    .filter(
      (c) =>
        c.cmd === "plugin:store|set" && c.args.key === PHONE_TEXT_SIZE_MAX_KEY,
    )
    .map((c) => c.args.value);

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

/** The preferences as the phone reads them from its file holding `stored`. */
async function phoneHolding(stored: Record<string, unknown>) {
  disk.files[FILE] = stored;
  const prefs = await loadPreferences();
  usePreferencesStore.setState(prefs);
}

const NAME = "Largest text size";

function open() {
  fireEvent.keyDown(screen.getByRole("combobox", { name: NAME }), {
    key: "ArrowDown",
  });
  return within(screen.getByRole("listbox")).getAllByRole("option");
}

describe("largest text size", () => {
  it("shows the shipped size", async () => {
    await phoneHolding({});
    render(<PhoneTextSizeMaxSetting />);
    expect(screen.getByRole("combobox", { name: NAME }).textContent).toBe(
      "XXXL",
    );
  });

  it("offers every iOS size in short words and stores the one picked", async () => {
    await phoneHolding({});
    render(<PhoneTextSizeMaxSetting />);
    const options = open();
    expect(options.map((o) => o.textContent)).toEqual([
      "Extra small",
      "Small",
      "Medium",
      "Large (iOS default)",
      "XL",
      "XXL",
      "XXXL",
      "Accessibility 1",
      "Accessibility 2",
      "Accessibility 3",
      "Accessibility 4",
      "Accessibility 5",
    ]);
    await act(async () => {
      fireEvent.click(options[11]);
    });
    expect(sizeWrites()).toEqual(["accessibility-extra-extra-extra-large"]);
    expect(disk.files[FILE]?.[PHONE_TEXT_SIZE_MAX_KEY]).toBe(
      "accessibility-extra-extra-extra-large",
    );
  });

  it("a stored value that is no iOS size is shown as an alert", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    await phoneHolding({ [PHONE_TEXT_SIZE_MAX_KEY]: "huge" });
    render(<PhoneTextSizeMaxSetting />);
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain(`${PHONE_TEXT_SIZE_MAX_KEY} is "huge"`);
    expect(alert.textContent).toContain("Using XXXL until you pick one.");
  });

  it("a refused save is said, never dropped", async () => {
    await phoneHolding({});
    refuse = "refused.";
    render(<PhoneTextSizeMaxSetting />);
    fireEvent.click(open()[0]);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe("Not saved. refused.");
  });
});
