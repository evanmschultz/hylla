// @vitest-environment jsdom

import { ThemeProvider } from "@/modules/theme";
import { clearMocks } from "@tauri-apps/api/mocks";
import { act, cleanup, render, screen } from "@testing-library/react";
import { toast } from "sonner";
import { afterAll, afterEach, describe, expect, it, vi } from "vitest";
import { Toaster } from "./sonner";

// The theme runs for real. Only the desktop answers, through Tauri's own IPC
// mock, at the true boundary. Installed before any module loads: some listen
// as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null, { shouldMockEvents: true });
});

afterEach(cleanup);
afterAll(clearMocks);

describe("Toaster", () => {
  it("draws the toast description in the theme's muted text colour", async () => {
    render(
      <ThemeProvider>
        <Toaster />
      </ThemeProvider>,
    );
    act(() => {
      toast("Saved", { description: "Two files changed" });
    });
    const description = await screen.findByText("Two files changed");
    expect(description.closest("[data-description]")?.className).toContain(
      "text-muted-foreground!",
    );
  });
});
