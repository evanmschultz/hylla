// @vitest-environment jsdom
import { KEYRING_SERVICE } from "@/modules/ai/config";
import { usePreferencesStore } from "@/modules/settings/preferences";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ModelsSection } from "./ModelsSection";
import { type Call, settingsHost } from "./settingsHost.test-support";

// The section, the keychain client, the preferences and the model panels run
// for real; only the native side answers, through Tauri's own IPC mock.
// Installed before any module loads: some ask the host as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("settings");
  mocks.mockIPC(() => null);
});

// The shipped build has the in-app chat off (`ModelsSection.shipped.test`).
// The chat's keychain code is kept for a build that turns it back on, and is
// reachable only with that compiled switch on, so this file turns it on.
vi.mock("@/modules/ai/lib/availability", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/modules/ai/lib/availability")>()),
  AI_CHAT_ON_THIS_BUILD: true,
}));

/** A read that never answers, so only the other one decides the screen. */
const never = () => new Promise<never>(() => {});

/** The keychain's `secrets_get_all`: one answer for provider keys, one for endpoints. */
let keychain: {
  providers: (accounts: string[]) => unknown;
  endpoints: (accounts: string[]) => unknown;
};
let calls: Call[];

/** The keychain reads the section made, by what they read. */
const reads = (what: "providers" | "endpoints") =>
  calls.filter(
    (c) =>
      c.cmd === "secrets_get_all" &&
      c.args.service === KEYRING_SERVICE &&
      (c.args.accounts as string[]).some((a) => a.startsWith("compat-")) ===
        (what === "endpoints"),
  );

beforeEach(() => {
  usePreferencesStore.setState({
    customEndpoints: [
      {
        id: "ep1",
        name: "Local",
        baseURL: "http://127.0.0.1:11434/v1",
        modelId: "llama3",
        contextLimit: 8192,
      },
    ],
  });
  keychain = {
    providers: (accounts) => accounts.map(() => null),
    endpoints: (accounts) => accounts.map(() => null),
  };
  ({ calls } = settingsHost({
    secrets_get_all: ({ accounts }) => {
      const list = accounts as string[];
      return list.some((a) => a.startsWith("compat-"))
        ? keychain.endpoints(list)
        : keychain.providers(list);
    },
  }));
});
afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

describe("the chat's keys, on a build that has the chat", () => {
  it("reads the keychain, and waits on it", async () => {
    keychain.providers = never;
    keychain.endpoints = never;

    render(<ModelsSection />);

    await waitFor(() => expect(reads("providers")).toHaveLength(1));
    expect(screen.getByText("Loading…")).toBeTruthy();
  });
});

describe("a keychain that cannot be read", () => {
  it("says so instead of showing no keys", async () => {
    keychain.providers = () => {
      throw "keychain locked";
    };
    keychain.endpoints = never;

    render(<ModelsSection />);

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Saved API keys could not be read");
    expect(screen.queryByText("Loading…")).toBeNull();
  });

  it("treats a failed endpoint read the same way", async () => {
    keychain.providers = never;
    keychain.endpoints = () => {
      throw "keychain locked";
    };

    render(<ModelsSection />);

    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Saved API keys could not be read");
  });

  it("reads again on Try again", async () => {
    keychain.providers = () => {
      throw "keychain locked";
    };
    keychain.endpoints = never;

    render(<ModelsSection />);
    const retry = await screen.findByRole("button", { name: "Try again" });
    expect(reads("providers")).toHaveLength(1);

    await act(async () => {
      fireEvent.click(retry);
    });

    await waitFor(() => expect(reads("providers")).toHaveLength(2));
    expect(reads("endpoints")).toHaveLength(2);
    await screen.findByRole("alert");
  });
});
