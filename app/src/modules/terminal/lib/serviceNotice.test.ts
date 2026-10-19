// @vitest-environment jsdom

import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import { sayTerminalServiceNotice } from "./reattach";

afterEach(() => {
  clearMocks();
  vi.restoreAllMocks();
});

// The desktop says what happened to the terminal service in its own title:
// a fixed title here would be false for some of what it says.
describe("the terminal service's notice", () => {
  it("shows the desktop's title over its words", async () => {
    mockWindows("main");
    mockIPC((cmd) =>
      cmd === "pty_service_notice"
        ? {
            title:
              "Your terminals run on an older terminal service. They keep working.",
            words: "Hylla could not check which terminals were closed.",
          }
        : null,
    );
    const warn = vi.spyOn(toast, "warning");
    await sayTerminalServiceNotice();
    expect(warn.mock.calls).toEqual([
      [
        "Your terminals run on an older terminal service. They keep working.",
        {
          id: "terminal-service",
          description: "Hylla could not check which terminals were closed.",
        },
      ],
    ]);
  });

  it("says nothing when there is nothing to say", async () => {
    mockWindows("main");
    mockIPC(() => null);
    const warn = vi.spyOn(toast, "warning");
    await sayTerminalServiceNotice();
    expect(warn).not.toHaveBeenCalled();
  });
});
