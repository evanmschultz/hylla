// @vitest-environment jsdom

import { usePreferencesStore } from "@/modules/settings/preferences";
import { ThemeProvider } from "@/modules/theme";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeAll, expect, it, vi } from "vitest";
import { GeneralSection } from "./GeneralSection";
import { type Answer, settingsHost } from "./settingsHost.test-support";

// The section, its rows and the store run for real; only the native side
// answers, through Tauri's own IPC mock. Installed before any module loads:
// some ask the host as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("settings");
  mocks.mockIPC(() => null);
});

beforeAll(() => {
  // jsdom has none; the zoom slider measures itself.
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  };
});

afterEach(async () => {
  cleanup();
  // Unmounting unlistens asynchronously; the mocks it calls must still exist.
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.unstubAllEnvs();
  vi.restoreAllMocks();
  usePreferencesStore.setState({ autostart: false });
});

const refuse =
  (why: string): Answer =>
  () => {
    throw why;
  };

/** The app store, refusing a write of the autostart preference only. */
function prefSaveRefused(): Record<string, Answer> {
  const rows: Record<string, unknown> = {};
  return {
    hylla_app_store_set: ({ key, value }) => {
      if (key === "autostart") throw "settings db is locked";
      rows[key as string] = value;
      return null;
    },
  };
}

async function general(answers: Record<string, Answer>) {
  vi.stubEnv("MODE", "development");
  vi.spyOn(console, "error").mockImplementation(() => {});
  const native = settingsHost(answers);
  await act(async () => {
    render(
      <ThemeProvider>
        <GeneralSection />
      </ThemeProvider>,
    );
  });
  return native;
}

const switchOf = () => screen.getByRole("switch", { name: "Launch at login" });

it("says what turning on Launch at login left behind when a step fails", async () => {
  const cases: {
    name: string;
    answers: () => Record<string, Answer>;
    said: string;
    checked: "true" | "false";
    rolledBack: boolean;
  }[] = [
    {
      name: "the login item refuses",
      answers: () => ({ "plugin:autostart|enable": refuse("denied") }),
      said: "Could not change Launch at login: denied",
      checked: "false",
      rolledBack: false,
    },
    {
      name: "the preference save refuses, the login item is put back",
      answers: () => ({
        ...prefSaveRefused(),
        "plugin:autostart|enable": () => null,
        "plugin:autostart|disable": () => null,
      }),
      said: "Could not save. Launch at login is unchanged.",
      checked: "false",
      rolledBack: true,
    },
    {
      name: "the preference save and the put-back both refuse",
      answers: () => ({
        ...prefSaveRefused(),
        "plugin:autostart|enable": () => null,
        "plugin:autostart|disable": refuse("denied"),
      }),
      said: "Launch at login is now on, but Hylla could not save the setting.",
      checked: "true",
      rolledBack: true,
    },
  ];
  for (const c of cases) {
    const native = await general(c.answers());
    await act(async () => {
      fireEvent.click(switchOf());
    });
    const alert = screen.getByTestId("autostart-error");
    expect(alert.getAttribute("role"), c.name).toBe("alert");
    expect(alert.textContent, c.name).toContain(c.said);
    expect(switchOf().getAttribute("aria-checked"), c.name).toBe(c.checked);
    expect(
      native.desktop.calls("plugin:autostart|disable").length > 0,
      c.name,
    ).toBe(c.rolledBack);
    if (!c.rolledBack) {
      expect(
        native.desktop
          .calls("hylla_app_store_set")
          .filter((a) => a.key === "autostart"),
        c.name,
      ).toEqual([]);
    }
    cleanup();
    await new Promise((r) => setTimeout(r, 0));
    clearMocks();
    usePreferencesStore.setState({ autostart: false });
  }
});

it("says so when the preference cannot follow a login item found on at open", async () => {
  await general({
    ...prefSaveRefused(),
    "plugin:autostart|is_enabled": () => true,
  });
  expect(screen.getByTestId("autostart-error").textContent).toContain(
    "Launch at login is now on, but Hylla could not save the setting.",
  );
  expect(switchOf().getAttribute("aria-checked")).toBe("true");
});
