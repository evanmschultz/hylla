// @vitest-environment jsdom
import { renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const keyring = vi.hoisted(() => ({
  getAllKeys: vi.fn(),
  getAllCustomEndpointKeys: vi.fn(async () => ({})),
  hasAnyKey: () => false,
  reportKeyringError: vi.fn(),
}));
const chat = vi.hoisted(() => ({
  apiKeys: {},
  setApiKeys: vi.fn(),
  setCustomEndpointKeys: vi.fn(),
  setSelectedModelId: vi.fn(),
  activeSessionId: null,
  hydrateSessions: vi.fn(async () => {}),
}));
const prefs = vi.hoisted(() => ({
  lmstudioModelId: "",
  lmstudioBaseURL: "",
  mlxModelId: "",
  mlxBaseURL: "",
  ollamaModelId: "",
  ollamaBaseURL: "",
  openaiCompatibleModelId: "",
  openaiCompatibleBaseURL: "",
  customEndpoints: [],
  hydrated: true,
  defaultModelId: "m",
  init: vi.fn(async () => {}),
}));

function zustand<S extends object>(state: S) {
  return Object.assign((select: (s: S) => unknown) => select(state), {
    getState: () => state,
  });
}

vi.mock("../lib/keyring", () => keyring);
// No build ships the chat; this covers the kept code as it runs once one does.
vi.mock("../lib/availability", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/availability")>()),
  AI_CHAT_ON_THIS_BUILD: true,
}));
vi.mock("../store/chatStore", () => ({ useChatStore: zustand(chat) }));
vi.mock("@/modules/settings/preferences", () => ({
  usePreferencesStore: zustand(prefs),
}));
vi.mock("@/modules/settings/store", () => ({
  onKeysChanged: async () => () => {},
}));
vi.mock("@/modules/agents/lib/review", () => ({
  firePendingReviewForSession: vi.fn(),
}));
vi.mock("../store/agentsStore", () => ({
  useAgentsStore: { getState: () => ({ hydrate: async () => {} }) },
}));
vi.mock("../store/snippetsStore", () => ({
  useSnippetsStore: { getState: () => ({ hydrate: async () => {} }) },
}));

import { useAiBootstrap } from "./useAiBootstrap";

beforeEach(() => {
  keyring.reportKeyringError.mockClear();
  chat.setApiKeys.mockClear();
  chat.setCustomEndpointKeys.mockClear();
});

describe("useAiBootstrap key loading", () => {
  it("reports a failed key read and still marks keys loaded", async () => {
    const failure = new Error("keychain locked");
    keyring.getAllKeys.mockRejectedValueOnce(failure);
    const { result } = renderHook(() => useAiBootstrap());
    await waitFor(() => expect(result.current.keysLoaded).toBe(true));
    expect(keyring.reportKeyringError).toHaveBeenCalledWith(failure);
    expect(chat.setApiKeys).not.toHaveBeenCalled();
  });

  it("reports a failed custom endpoint key read", async () => {
    const failure = new Error("endpoint keychain locked");
    keyring.getAllKeys.mockResolvedValueOnce({});
    keyring.getAllCustomEndpointKeys.mockRejectedValueOnce(failure);
    const { result } = renderHook(() => useAiBootstrap());
    await waitFor(() =>
      expect(keyring.reportKeyringError).toHaveBeenCalledWith(failure),
    );
    expect(result.current.keysLoaded).toBe(true);
    expect(chat.setCustomEndpointKeys).not.toHaveBeenCalled();
  });
});
