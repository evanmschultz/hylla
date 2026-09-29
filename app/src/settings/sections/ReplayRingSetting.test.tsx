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
  terminalReplayRingBytes: 1024 * 1024,
  terminalReplayRingFault: null as string | null,
}));
const setTerminalReplayRingBytes = vi.hoisted(() => vi.fn(async () => {}));

vi.mock("@/modules/settings/preferences", () => ({
  usePreferencesStore: (selector: (s: typeof prefs) => unknown) =>
    selector(prefs),
}));
vi.mock("@/modules/settings/store", () => ({ setTerminalReplayRingBytes }));

import { ReplayRingSetting } from "./ReplayRingSetting";

beforeAll(() => {
  Element.prototype.scrollIntoView = () => {};
  Element.prototype.hasPointerCapture = () => false;
});

afterEach(() => {
  cleanup();
  prefs.terminalReplayRingBytes = 1024 * 1024;
  prefs.terminalReplayRingFault = null;
  setTerminalReplayRingBytes.mockClear();
});

function open() {
  fireEvent.keyDown(screen.getByRole("combobox", { name: "Kept for reload" }), {
    key: "ArrowDown",
  });
  return within(screen.getByRole("listbox")).getAllByRole("option");
}

describe("kept for reload", () => {
  it("offers sizes in short words and stores the one picked", () => {
    render(<ReplayRingSetting />);
    const options = open();
    expect(options.map((o) => o.textContent)).toEqual([
      "256 KB",
      "1 MB",
      "4 MB",
      "16 MB",
    ]);
    fireEvent.click(options[2]);
    expect(setTerminalReplayRingBytes).toHaveBeenCalledWith(4 * 1024 * 1024);
  });

  it("a hand-edited size stays in the list", () => {
    prefs.terminalReplayRingBytes = 512 * 1024;
    render(<ReplayRingSetting />);
    expect(open().map((o) => o.textContent)).toContain("512 KB");
  });

  it("a stored size no terminal can open with is shown as an alert", () => {
    prefs.terminalReplayRingFault =
      "terminal.replay_ring_bytes is -1. Use a whole number of bytes, at least 16384.";
    render(<ReplayRingSetting />);
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("terminal.replay_ring_bytes is -1");
    expect(alert.textContent).toContain("Using 1 MB until you pick one.");
  });

  it("a refused save is said, never dropped", async () => {
    setTerminalReplayRingBytes.mockRejectedValueOnce(new Error("refused."));
    render(<ReplayRingSetting />);
    fireEvent.click(open()[0]);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toBe("Not saved. refused.");
  });
});
