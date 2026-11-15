// @vitest-environment jsdom

import { ThemeProvider } from "@/modules/theme";
import { storedPrefs, themeDesk } from "@/modules/theme/themeDesk.test-support";
import { clearMocks } from "@tauri-apps/api/mocks";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { toast } from "sonner";
import {
  afterAll,
  afterEach,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";
import { Toaster } from "./sonner";
import { settleToasts } from "./sonner.test-support";

/**
 * The real toaster under the real theme provider; only the desktop answers,
 * through Tauri's IPC mock, with settings that hold the dark mode.
 */
beforeEach(() => {
  themeDesk({
    hylla_app_store_entries: storedPrefs({ theme: "dark" }),
    // Loading the settings carries old font rows forward, a write.
    hylla_app_store_set: () => null,
    theme_authority_snapshot: () => null,
  });
  vi.stubGlobal(
    "matchMedia",
    vi.fn(() => ({
      matches: false,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    })),
  );
});

afterEach(async () => {
  cleanup();
  // The provider lets go of its listeners as it unmounts, through the desktop.
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});
afterAll(settleToasts);

describe("Toaster", () => {
  it("on the phone, adds no empty landmark, and still says each toast", async () => {
    vi.stubEnv("MODE", "mobile");
    render(
      <ThemeProvider>
        <Toaster />
      </ThemeProvider>,
    );
    // No keyboard shortcut to name, and nothing to land on while empty.
    expect(screen.queryByRole("region")).toBeNull();
    expect(
      document.querySelector("section[aria-live]")?.getAttribute("aria-live"),
    ).toBe("polite");
    act(() => {
      toast("Saved");
    });
    expect(await screen.findByText("Saved")).toBeTruthy();
    // Drawn again with the toast, it is still no landmark.
    expect(screen.queryByRole("region")).toBeNull();
  });

  it("on the desktop, names the region with its shortcut", () => {
    render(
      <ThemeProvider>
        <Toaster />
      </ThemeProvider>,
    );
    expect(
      screen.getByRole("region", { name: "Notifications alt+T" }),
    ).toBeTruthy();
  });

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
    // In the mode the settings hold, though the system asks for light.
    await waitFor(() =>
      expect(
        description
          .closest("[data-sonner-toaster]")
          ?.getAttribute("data-sonner-theme"),
      ).toBe("dark"),
    );
  });

  it("shows a toast raised before it was drawn, and none an earlier layer drew", async () => {
    // Raised while no layer is drawn, as a phone's drafts notice is before
    // its paired screen loads.
    toast.error("Raised before the layer", { duration: Infinity });
    render(
      <ThemeProvider>
        <Toaster />
      </ThemeProvider>,
    );
    expect(await screen.findByText("Raised before the layer")).toBeTruthy();
    // The earlier tests' toasts were drawn by their layers: not shown again.
    expect(screen.queryByText("Saved")).toBeNull();
  });
});
