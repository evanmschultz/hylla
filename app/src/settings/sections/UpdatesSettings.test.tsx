// @vitest-environment jsdom

import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

const prefs = vi.hoisted(() => ({
  updateMode: "ask",
  updateChannel: "stable",
  updateApply: "on_quit",
  updateFaults: {} as Record<string, string>,
}));
const setUpdatePref = vi.hoisted(() => vi.fn(async () => {}));

vi.mock("@/modules/settings/preferences", () => ({
  usePreferencesStore: (selector: (s: typeof prefs) => unknown) =>
    selector(prefs),
}));
vi.mock("@/modules/settings/store", () => ({ setUpdatePref }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { UpdatesSettings } from "./UpdatesSettings";

beforeAll(() => {
  Element.prototype.scrollIntoView = () => {};
  Element.prototype.hasPointerCapture = () => false;
});

afterEach(() => {
  cleanup();
  prefs.updateFaults = {};
  setUpdatePref.mockClear();
});

function open(name: string) {
  fireEvent.keyDown(screen.getByRole("combobox", { name }), {
    key: "ArrowDown",
  });
  return within(screen.getByRole("listbox")).getAllByRole("option");
}

describe("updates settings", () => {
  it("offers every declared value, in short words", () => {
    render(<UpdatesSettings />);
    expect(open("Get updates").map((o) => o.textContent)).toEqual([
      "Install for me",
      "Ask me first",
      "Only when I check",
      "Never check",
    ]);
    cleanup();
    render(<UpdatesSettings />);
    expect(open("Channel").map((o) => o.textContent)).toEqual([
      "Stable",
      "Beta",
      "Dev",
    ]);
    cleanup();
    render(<UpdatesSettings />);
    expect(open("Restart to update").map((o) => o.textContent)).toEqual([
      "Right away",
      "When I quit",
      "When no command runs",
    ]);
  });

  it("picking one stores it", () => {
    render(<UpdatesSettings />);
    fireEvent.click(open("Restart to update")[2]);
    expect(setUpdatePref).toHaveBeenCalledWith("updateApply", "when_idle");
  });

  it("a refused save is said in the pane, never dropped", async () => {
    setUpdatePref.mockRejectedValueOnce(new Error("updates.mode is 7."));
    render(<UpdatesSettings />);
    fireEvent.click(open("Get updates")[0]);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe("Not saved. updates.mode is 7.");
  });

  it("a stored value Hylla does not know is shown as an alert", () => {
    prefs.updateFaults = {
      updateMode:
        'updates.mode is "nightly". Use one of: auto, ask, manual, off.',
    };
    render(<UpdatesSettings />);
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain('updates.mode is "nightly"');
    expect(alert.textContent).toContain(
      "Using “Ask me first” until you pick one.",
    );
  });
});
