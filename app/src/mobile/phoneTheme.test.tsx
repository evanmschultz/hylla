// @vitest-environment jsdom

import { setLinkStatus } from "@/lib/remote/linkStatus";
import { ThemeProvider, useTheme } from "@/modules/theme";
import { authority } from "@/modules/theme/themeDesk.test-support";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { forgetDesktopListeners, setRemoteInvoker } from "./ipc/routes";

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
});
