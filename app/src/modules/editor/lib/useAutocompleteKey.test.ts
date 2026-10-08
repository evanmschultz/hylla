// @vitest-environment jsdom
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { toast } from "sonner";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { getProvider } from "@/modules/ai/config";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { emitKeysChanged } from "@/modules/settings/store";
import { useAutocompleteKey } from "./useAutocompleteKey";

// No build ships the chat, and autocomplete reads the chat's keys, so on every
// shipped build the key is never read. These cover the kept code as it runs
// once a build turns the chat back on. Everything else here is real: the
// keyring, the settings store and its key-change event; only the desktop's
// `secrets_*` commands are answered, through Tauri's own IPC mock.
vi.mock("@/modules/ai/lib/availability", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/modules/ai/lib/availability")>()),
  AI_CHAT_ON_THIS_BUILD: true,
}));

/** Every keychain account read, in order. */
let reads: string[];
/** What the keychain answers each read with, in order. */
let answers: (() => Promise<string | null>)[];

/** A read that settles only when the test says so. */
function pending() {
  let resolve!: (v: string | null) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<string | null>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const account = (provider: Parameters<typeof getProvider>[0]) =>
  getProvider(provider).keyringAccount;

beforeEach(() => {
  reads = [];
  answers = [];
  mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      switch (cmd) {
        case "secrets_get": {
          reads.push(String(args.account));
          const next = answers.shift();
          if (!next) throw new Error(`no answer queued for ${args.account}`);
          return next();
        }
        // The old app's keys: none were saved.
        case "secrets_get_all":
          return (args.accounts as string[]).map(() => null);
        default:
          throw new Error(`unanswered IPC command: ${cmd}`);
      }
    },
    { shouldMockEvents: true },
  );
  usePreferencesStore.setState({
    autocompleteProvider: "openai",
    autocompleteModelId: "gpt",
  });
});

// A hook left mounted stays subscribed to the shared store and would consume
// the next test's queued reads.
afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.restoreAllMocks();
});

const answer = (value: string | null) => () => Promise.resolve(value);
const refuse = (error: Error) => () => Promise.reject(error);

/** The read failure the keyring reports, as the person sees it. */
const readFailure = [
  "Saved API keys could not be read",
  expect.objectContaining({ id: "keyring-read" }),
];

describe("the autocomplete key", () => {
  it("reports a failed read and holds no key", async () => {
    const shown = vi.spyOn(toast, "error");
    answers.push(refuse(new Error("keychain locked")));

    const { result } = renderHook(() => useAutocompleteKey());

    await waitFor(() => expect(shown).toHaveBeenCalledWith(...readFailure));
    expect(reads).toEqual([account("openai")]);
    expect(result.current.current).toBeNull();
  });

  it("never sends the old provider's key to a new one", async () => {
    const shown = vi.spyOn(toast, "error");
    answers.push(answer("sk-openai"));
    const { result } = renderHook(() => useAutocompleteKey());
    await waitFor(() => expect(result.current.current).toBe("sk-openai"));

    const next = pending();
    answers.push(() => next.promise);
    act(() => usePreferencesStore.setState({ autocompleteProvider: "groq" }));

    // While the new key is still being read, the old one is already gone.
    await waitFor(() => expect(reads[reads.length - 1]).toBe(account("groq")));
    expect(result.current.current).toBeNull();

    // And a read that fails leaves it gone.
    await act(async () => {
      next.reject(new Error("keychain locked"));
      await next.promise.catch(() => {});
    });
    await waitFor(() => expect(shown).toHaveBeenCalledTimes(1));
    expect(shown).toHaveBeenCalledWith(...readFailure);
    expect(result.current.current).toBeNull();
  });

  it("keeps the newest read when an older one answers last", async () => {
    const first = pending();
    const second = pending();
    answers.push(
      () => first.promise,
      () => second.promise,
    );
    const { result } = renderHook(() => useAutocompleteKey());
    await waitFor(() => expect(reads).toHaveLength(1));

    // A key saved in Settings, in any window.
    await act(() => emitKeysChanged());
    await waitFor(() => expect(reads).toHaveLength(2));
    await act(async () => {
      second.resolve("sk-new");
      await second.promise;
    });
    await act(async () => {
      first.resolve("sk-old");
      await first.promise;
    });
    await act(async () => {
      for (let i = 0; i < 5; i++) await Promise.resolve();
    });

    expect(result.current.current).toBe("sk-new");
  });

  it("reports a failure after a saved key changes", async () => {
    const shown = vi.spyOn(toast, "error");
    answers.push(answer("sk-a"));
    const { result } = renderHook(() => useAutocompleteKey());
    await waitFor(() => expect(result.current.current).toBe("sk-a"));

    answers.push(refuse(new Error("User interaction is not allowed.")));
    await act(() => emitKeysChanged());

    await waitFor(() => expect(shown).toHaveBeenCalledWith(...readFailure));
    expect(result.current.current).toBeNull();
  });

  it("reads an endpoint's own slot for an OpenAI-compatible model", async () => {
    answers.push(answer("sk-ep"));
    usePreferencesStore.setState({
      autocompleteProvider: "openai-compatible",
      autocompleteModelId: "compat-ep1",
    });
    const { result } = renderHook(() => useAutocompleteKey());
    await waitFor(() => expect(result.current.current).toBe("sk-ep"));
    expect(reads).toEqual(["compat-ep1-api-key"]);
  });

  it("reads nothing for a model on this machine", async () => {
    usePreferencesStore.setState({ autocompleteProvider: "ollama" });
    const { result } = renderHook(() => useAutocompleteKey());
    await act(async () => {
      for (let i = 0; i < 5; i++) await Promise.resolve();
    });
    expect(reads).toEqual([]);
    expect(result.current.current).toBeNull();
  });
});
