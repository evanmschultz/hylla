// @vitest-environment jsdom

import {
  clearDesktop,
  type PairingDesktop,
} from "@/features/pairing/desktop.test-support";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it } from "vitest";
import { settingsHost } from "./sections/settingsHost.test-support";

// The window, every section and the settings store run for real, on a
// desktop with nothing saved, answered through Tauri's own IPC mock.
// Installed before any module loads: some ask the host as they import.
let desktop: PairingDesktop;
({ desktop } = settingsHost());
const { SettingsApp: Window } = await import("./SettingsApp");
const { ThemeProvider } = await import("@/modules/theme");

function SettingsApp(props: {
  embedded?: boolean;
  initialTab?: Parameters<typeof Window>[0]["initialTab"];
}) {
  return (
    <ThemeProvider>
      <Window {...props} />
    </ThemeProvider>
  );
}

beforeAll(() => {
  Element.prototype.scrollIntoView ??= () => {};
  Element.prototype.hasPointerCapture ??= () => false;
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});
beforeEach(() => {
  ({ desktop } = settingsHost());
});
afterEach(async () => {
  cleanup();
  try {
    expect(desktop.refused()).toEqual([]);
  } finally {
    await clearDesktop();
  }
});

/** The saved settings are in and the open section has drawn. */
async function drawn() {
  await screen.findByRole("combobox", { name: "Font weight" });
}

async function search(text: string) {
  const box = screen.getByRole("searchbox", { name: "Search settings" });
  await act(async () => {
    fireEvent.change(box, { target: { value: text } });
  });
  return box;
}

async function pick(name: RegExp) {
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name }));
    await new Promise((r) => setTimeout(r, 20));
  });
}

/** What the search said, beside the sections' own status lines. */
const said = () => screen.getByRole("status", { name: "Search result" });

const row = (title: string) =>
  document.querySelector(`[data-setting-title="${title}"]`);

describe("searching Settings", () => {
  it.each([
    ["window", false],
    ["phone sheet", true],
  ])("has a search box at the top (%s)", async (_name, embedded) => {
    render(<SettingsApp embedded={embedded} />);
    await drawn();
    const box = screen.getByRole("searchbox", { name: "Search settings" });
    const first = document.querySelector("main input, main button");
    expect(first).toBe(box);
  });

  it("jumps to a setting on another tab, marks it and puts focus on its control", async () => {
    render(<SettingsApp />);
    await drawn();
    await search("vim");
    await pick(/Vim mode/);
    expect(
      screen.getByRole("tab", { name: /Editor/ }).getAttribute("aria-selected"),
    ).toBe("true");
    expect(row("Vim mode")?.hasAttribute("data-setting-found")).toBe(true);
    expect(row("Vim mode")?.contains(document.activeElement)).toBe(true);
  });

  it("finds by description words and moves the mark to the new row", async () => {
    render(<SettingsApp />);
    await drawn();
    await search("vim");
    await pick(/Vim mode/);
    await search("thick code");
    await pick(/^Font weight/);
    expect(row("Font weight")?.hasAttribute("data-setting-found")).toBe(true);
    expect(document.querySelectorAll("[data-setting-found]")).toHaveLength(1);
  });

  it("a row behind a switch takes you to the switch and says so", async () => {
    render(<SettingsApp />);
    await drawn();
    await search("terminal letter spacing");
    await pick(/Terminal letter spacing/);
    expect(
      row("Own font for the terminal")?.hasAttribute("data-setting-found"),
    ).toBe(true);
    expect(said().textContent).toMatch(
      /Terminal letter spacing shows when Own font for the terminal is on/,
    );
  });

  // The palette's "Terminal sessions" opens the Terminal tab, whose fonts
  // come first: it must land on the sessions, not on the tab's top.
  it.each([
    ["window", false],
    ["phone sheet", true],
  ])("opened at a part, lands on that part (%s)", async (_name, embedded) => {
    render(<SettingsApp embedded={embedded} initialTab="terminal-sessions" />);
    await screen.findByRole("switch", { name: "Own font for the terminal" });
    await act(async () => {
      await new Promise((r) => setTimeout(r, 100));
    });
    expect(
      screen
        .getByRole("tab", { name: /Terminal/ })
        .getAttribute("aria-selected"),
    ).toBe("true");
    expect(
      row("Terminal sessions")?.contains(document.activeElement) ?? false,
    ).toBe(true);
  });

  it("says when nothing matches", async () => {
    render(<SettingsApp />);
    await drawn();
    await search("zebra");
    expect(said().textContent).toMatch(/No setting matches/);
  });

  it("Enter takes the best match", async () => {
    render(<SettingsApp />);
    await drawn();
    const box = await search("vim");
    await act(async () => {
      fireEvent.keyDown(box, { key: "Enter" });
      await new Promise((r) => setTimeout(r, 20));
    });
    expect(row("Vim mode")?.hasAttribute("data-setting-found")).toBe(true);
  });
});
