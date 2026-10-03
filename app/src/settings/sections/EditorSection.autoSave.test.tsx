// @vitest-environment jsdom

/**
 * The auto save control as a person meets it. Native commands answer through
 * Tauri's own IPC mock; the preferences store and its setters are the real
 * ones, so a pick is proven by the write that reaches the desktop.
 */

import {
  AUTO_SAVE_MODES,
  type AutoSaveMode,
} from "@/modules/settings/autoSaveMode";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { AutoSaveSettings } from "@/settings/sections/EditorSection";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";

let written: [string, unknown][] = [];

beforeAll(() => {
  // jsdom lacks these; Radix Select calls them when its list opens.
  Element.prototype.scrollIntoView = () => {};
  Element.prototype.hasPointerCapture = () => false;
});

beforeEach(() => {
  written = [];
  mockWindows("settings");
  mockIPC(
    (cmd, payload) => {
      if (cmd === "hylla_app_store_set") {
        const args = payload as { key: string; value: unknown };
        written.push([args.key, args.value]);
      }
      if (cmd === "hylla_app_store_entries") return [];
      return null;
    },
    { shouldMockEvents: true },
  );
});

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

function showMode(mode: AutoSaveMode, delay = 1000): void {
  act(() => {
    usePreferencesStore.setState({
      editorAutoSaveMode: mode,
      editorAutoSaveDelay: delay,
    });
  });
}

function openModes() {
  render(<AutoSaveSettings />);
  fireEvent.keyDown(screen.getByRole("combobox", { name: "Auto save" }), {
    key: "ArrowDown",
  });
  return within(screen.getByRole("listbox")).getAllByRole("option");
}

describe("auto save settings", () => {
  it("the dropdown offers all four modes, with labels short enough for a phone (DL-461)", () => {
    showMode("onFocusChange");
    const options = openModes();
    expect(options.map((o) => o.textContent)).toEqual([
      "Off",
      "After a delay",
      "On editor leave",
      "On window leave",
    ]);
    expect(options).toHaveLength(AUTO_SAVE_MODES.length);
  });

  it("the longer explanation is help text under the control, describing it", () => {
    const seen = new Set<string>();
    for (const mode of AUTO_SAVE_MODES) {
      showMode(mode);
      render(<AutoSaveSettings />);
      const select = screen.getByRole("combobox", { name: "Auto save" });
      const helpId = select.getAttribute("aria-describedby") ?? "";
      const help = document.getElementById(helpId);
      expect(help, mode).not.toBe(null);
      const text = help?.textContent ?? "";
      expect(text.length, mode).toBeGreaterThan(10);
      seen.add(text);
      cleanup();
    }
    // Each mode says what it does, not one sentence for all.
    expect(seen.size).toBe(AUTO_SAVE_MODES.length);
  });

  it("picking a mode stores it", async () => {
    showMode("off");
    const options = openModes();
    fireEvent.click(options[2]);
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });
    expect(new Map(written).get("editorAutoSaveMode")).toBe("onFocusChange");
  });

  it("names the save shortcut", () => {
    showMode("off");
    render(<AutoSaveSettings />);
    expect(screen.getByText(/When to save without .+S\./)).toBeTruthy();
  });

  // The phone has no Ctrl key; its save is the Save button.
  it("on the phone, names the Save button and no key", () => {
    vi.stubEnv("MODE", "mobile");
    try {
      const shown: string[] = [];
      for (const mode of AUTO_SAVE_MODES) {
        showMode(mode);
        const { container } = render(<AutoSaveSettings />);
        shown.push(container.textContent ?? "");
        cleanup();
      }
      const all = shown.join("\n");
      expect(all).not.toMatch(/Ctrl|⌘|Cmd|press|click/i);
      expect(shown[0]).toContain("When to save without tapping Save.");
      expect(shown[0]).toContain("Saves only when you tap Save.");
    } finally {
      vi.unstubAllEnvs();
    }
  });

  it("shows the wait time only for afterDelay, in seconds", () => {
    for (const mode of AUTO_SAVE_MODES) {
      showMode(mode);
      render(<AutoSaveSettings />);
      const wait = screen.queryByLabelText("Wait time in seconds");
      expect(wait !== null, mode).toBe(mode === "afterDelay");
      if (wait) expect((wait as HTMLInputElement).value).toBe("1");
      cleanup();
    }
  });

  it("a wait typed in seconds is stored in milliseconds", async () => {
    showMode("afterDelay");
    render(<AutoSaveSettings />);
    const wait = screen.getByLabelText("Wait time in seconds");
    fireEvent.change(wait, { target: { value: "2.5" } });
    fireEvent.blur(wait);
    await act(async () => {
      await new Promise((r) => setTimeout(r, 0));
    });
    expect(new Map(written).get("editorAutoSaveDelay")).toBe(2500);
  });
});
