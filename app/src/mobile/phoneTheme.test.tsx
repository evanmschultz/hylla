// @vitest-environment jsdom

import { setLinkStatus } from "@/lib/remote/linkStatus";
import { ThemeProvider, useTheme } from "@/modules/theme";
import { authority } from "@/modules/theme/themeDesk.test-support";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { forgetDesktopListeners, setRemoteInvoker } from "./ipc/routes";
import { stubBrowserGaps } from "./phoneShell.test-support";

/**
 * The phone's graph: every desktop command rides the real IPC shim and its
 * router, so with no link it is refused as not connected, exactly as on a cold
 * start with the desktop away. Only the phone's own IPC and the desktop at the
 * far end of the link are stand-ins.
 */

const PHONE_LOCAL: Record<string, unknown> = {
  "plugin:store|load": 1,
  "plugin:store|entries": [],
  "plugin:event|listen": 1,
  "plugin:event|unlisten": null,
};

function ThemeId() {
  return <output data-testid="theme-id">{useTheme().themeId}</output>;
}

async function settle(): Promise<void> {
  await act(async () => {
    for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
  });
}

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  setRemoteInvoker(null);
  setLinkStatus("connecting");
  forgetDesktopListeners();
  clearMocks();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("the phone's theme across a cold offline start", () => {
  it("shows no theme alert offline, and loads the desktop's theme once the link is up", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    mockIPC((cmd) => {
      if (cmd in PHONE_LOCAL) return PHONE_LOCAL[cmd];
      throw new Error(`the phone's IPC was asked for ${cmd}`);
    });
    setLinkStatus("lost");

    render(
      <ThemeProvider>
        <p>the saved board</p>
        <ThemeId />
      </ThemeProvider>,
    );
    await settle();

    // The link's own notice says the desktop is away; nothing red repeats it.
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByText("the saved board")).toBeTruthy();

    const asked: string[] = [];
    setRemoteInvoker(async <T,>(cmd: string): Promise<T> => {
      asked.push(cmd);
      if (cmd === "theme_authority_snapshot") {
        return authority(3, "desk-theme", ["desk-theme"]) as T;
      }
      if (cmd === "plugin:event|listen") return 41 as T;
      if (cmd === "plugin:event|unlisten") return null as T;
      throw new Error(`the desktop was asked for ${cmd}`);
    });
    act(() => setLinkStatus("live"));
    await settle();

    // The link coming back changes no theme, so no change event asks; the
    // phone asks for the snapshot it missed by itself.
    expect(asked).toContain("theme_authority_snapshot");
    expect(screen.getByTestId("theme-id").textContent).toBe("desk-theme");
    expect(screen.queryByRole("alert")).toBeNull();
  });

  // The desktop's theme, once adopted, is the phone's look: a cold start with
  // the desktop away shows it again, not the shipped default, until the link
  // brings the live one.
  it("keeps the last adopted desktop theme across a cold offline start", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    stubBrowserGaps();
    mockIPC((cmd) => {
      if (cmd in PHONE_LOCAL) return PHONE_LOCAL[cmd];
      throw new Error(`the phone's IPC was asked for ${cmd}`);
    });
    const desk = (selected: string, revision: number) =>
      setRemoteInvoker(async <T,>(cmd: string): Promise<T> => {
        if (cmd === "theme_authority_snapshot") {
          return authority(revision, selected, [selected]) as T;
        }
        if (cmd === "plugin:event|listen") return 41 as T;
        if (cmd === "plugin:event|unlisten") return null as T;
        throw new Error(`the desktop was asked for ${cmd}`);
      });
    const root = document.documentElement;
    const shown = () => ({
      id: screen.getByTestId("theme-id").textContent,
      background: root.style.getPropertyValue("--background"),
    });

    // First launch: the link comes up and the desktop's theme is adopted.
    setLinkStatus("lost");
    const first = render(
      <ThemeProvider>
        <ThemeId />
      </ThemeProvider>,
    );
    await settle();
    desk("desk-theme", 3);
    act(() => setLinkStatus("live"));
    await settle();
    expect(shown()).toEqual({ id: "desk-theme", background: "#101010" });
    first.unmount();
    await settle();

    // Cold start with the desktop away: the same look, from what was kept.
    setRemoteInvoker(null);
    setLinkStatus("lost");
    root.removeAttribute("style");
    render(
      <ThemeProvider>
        <ThemeId />
      </ThemeProvider>,
    );
    await settle();
    expect(shown()).toEqual({ id: "desk-theme", background: "#101010" });
    expect(screen.queryByRole("alert")).toBeNull();

    // The link back: the live desktop theme wins over the kept one.
    desk("desk-next", 4);
    act(() => setLinkStatus("live"));
    await settle();
    expect(shown()).toEqual({ id: "desk-next", background: "#101010" });
  });
});
