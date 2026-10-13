// @vitest-environment jsdom
import { settingsHost } from "@/settings/sections/settingsHost.test-support";
import { renderHook, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

const toast = vi.hoisted(() => ({ error: vi.fn(), info: vi.fn() }));
vi.mock("sonner", () => ({ toast }));
// No build ships the chat; this covers the kept code as it runs once one does.
// The switch is a build-time constant, set here as a build would set it.
vi.mock("../lib/availability", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/availability")>()),
  AI_CHAT_ON_THIS_BUILD: true,
}));

const ENDPOINT = {
  id: "ep1",
  name: "Local",
  baseURL: "http://127.0.0.1:1234/v1",
  modelId: "qwen",
  contextLimit: 8000,
};

/** Why the keychain refuses each read, by whether it asks for an endpoint's key. */
const keychain: { providers: string | null; endpoints: string | null } = {
  providers: null,
  endpoints: null,
};

// The desktop across Tauri's IPC: its settings rows hold one custom endpoint,
// and its keychain answers or refuses as the test says. The keyring, the
// stores and the hook run for real.
const host = settingsHost(
  {
    secrets_get_all: ({ accounts }) => {
      const asked = accounts as string[];
      const why = asked.some((a) => a.startsWith("compat-"))
        ? keychain.endpoints
        : keychain.providers;
      if (why !== null) throw why;
      return asked.map(() => null);
    },
  },
  { desktop: { customEndpoints: [ENDPOINT] }, files: {} },
  "main",
);

const { useAiBootstrap } = await import("./useAiBootstrap");
const { useChatStore } = await import("../store/chatStore");

describe("useAiBootstrap key loading", () => {
  it("reports a failed key read and still marks keys loaded", async () => {
    keychain.providers = "keychain locked";
    keychain.endpoints = null;
    toast.error.mockClear();
    const keysBefore = useChatStore.getState().apiKeys;
    const { result, unmount } = renderHook(() => useAiBootstrap());
    await waitFor(() => expect(result.current.keysLoaded).toBe(true));
    await waitFor(() =>
      expect(toast.error).toHaveBeenCalledWith(
        "Saved API keys could not be read",
        expect.anything(),
      ),
    );
    expect(useChatStore.getState().apiKeys).toBe(keysBefore);
    unmount();
  });

  it("reports a failed custom endpoint key read", async () => {
    keychain.providers = null;
    keychain.endpoints = "endpoint keychain locked";
    toast.error.mockClear();
    const endpointKeysBefore = useChatStore.getState().customEndpointKeys;
    const { result, unmount } = renderHook(() => useAiBootstrap());
    await waitFor(() =>
      expect(toast.error).toHaveBeenCalledWith(
        "Saved API keys could not be read",
        expect.anything(),
      ),
    );
    // The endpoint's key was asked for: the read reached the keychain.
    expect(
      host.desktop
        .calls("secrets_get_all")
        .some((a) => (a.accounts as string[]).includes("compat-ep1-api-key")),
    ).toBe(true);
    expect(result.current.keysLoaded).toBe(true);
    expect(useChatStore.getState().customEndpointKeys).toBe(endpointKeysBefore);
    unmount();
  });
});
