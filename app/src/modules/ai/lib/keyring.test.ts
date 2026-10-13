// @vitest-environment jsdom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// In-memory stand-in for the desktop's `secrets_*` commands, answered through
// Tauri's own IPC mock: the keyring and Tauri's `invoke` run for real, and the
// real Keychain is never reached.
const vault = (() => {
  const entries = new Map<string, string>();
  const failures = new Map<string, Error>();
  const calls: { cmd: string; service: string; account?: unknown }[] = [];
  /** What `secrets_get_all` answers instead of the entries, when set. */
  const batch: { answer?: unknown } = {};
  const slot = (service: unknown, account: unknown) => `${service}::${account}`;
  const handle = async (cmd: string, args: Record<string, unknown>) => {
    const service = String(args.service);
    calls.push({ cmd, service, account: args.account ?? args.accounts });
    const err = failures.get(`${cmd}:${service}`);
    if (err) throw err;
    switch (cmd) {
      case "secrets_get":
        return entries.get(slot(service, args.account)) ?? null;
      case "secrets_get_all":
        if ("answer" in batch) return batch.answer;
        return (args.accounts as string[]).map(
          (a) => entries.get(slot(service, a)) ?? null,
        );
      case "secrets_set":
        entries.set(slot(service, args.account), String(args.password));
        return null;
      case "secrets_delete":
        entries.delete(slot(service, args.account));
        return null;
      default:
        throw new Error(`unexpected command ${cmd}`);
    }
  };
  return { entries, failures, calls, batch, slot, handle };
})();

const toast = vi.hoisted(() => ({ error: vi.fn(), info: vi.fn() }));

/**
 * `isTauriRuntime()` asks whether a Tauri host answers IPC, and the keyring
 * asks it before reaching for a keychain. With the host gone, Tauri's own
 * `clearMocks` takes its `invoke` away, as a browser tab has none.
 */
function inTauriHost(yes: boolean): void {
  if (yes)
    mockIPC((cmd, args) =>
      vault.handle(cmd, (args ?? {}) as Record<string, unknown>),
    );
  else clearMocks();
}

vi.mock("sonner", () => ({ toast }));
// No build ships the chat. These cover the kept code as it runs once a build
// declares the chat on, set before any import reads it; the shipped value has
// its own test below.
vi.hoisted(() => vi.stubEnv("VITE_HYLLA_AI_CHAT", "on"));

import { getProvider } from "../config";
import {
  clearCustomEndpointKey,
  clearKey,
  getAllCustomEndpointKeys,
  getAllKeys,
  getCustomEndpointKey,
  getKey,
  KeychainUnavailable,
  KeyringContractError,
  KeyringReadError,
  LEGACY_KEYRING_SERVICE,
  reportKeyringError,
  reportKeyringWriteError,
  setCustomEndpointKey,
  setKey,
} from "./keyring";

const SERVICE = "hylla";
const openai = getProvider("openai").keyringAccount;
const endpoint = (id: string) =>
  ({ id }) as Parameters<typeof getAllCustomEndpointKeys>[0][number];

beforeEach(() => {
  inTauriHost(true);
  vault.entries.clear();
  vault.failures.clear();
  vault.calls.length = 0;
  delete vault.batch.answer;
  toast.error.mockClear();
  toast.info.mockClear();
});

afterEach(() => clearMocks());

describe("keyring service", () => {
  it("stores and reads under the hylla service", async () => {
    vault.entries.set(vault.slot(SERVICE, openai), "sk-new");
    expect(await getKey("openai")).toBe("sk-new");
    expect((await getAllKeys()).openai).toBe("sk-new");
  });

  it("reads an absent key as null", async () => {
    expect(await getKey("openai")).toBeNull();
    expect((await getAllKeys()).openai).toBeNull();
    expect(await getCustomEndpointKey("e1")).toBeNull();
    expect(await getAllCustomEndpointKeys([endpoint("e1")])).toEqual({
      e1: null,
    });
  });

  it("writes only under the hylla service, and only reads the old one", async () => {
    await setKey("openai", "sk-a");
    await getKey("openai");
    await getAllKeys();
    await clearKey("openai");
    await setCustomEndpointKey("e1", "sk-e1");
    await getCustomEndpointKey("e1");
    await getAllCustomEndpointKeys([endpoint("e1")]);
    await clearCustomEndpointKey("e1");
    const commands = new Set(vault.calls.map((c) => c.cmd));
    expect(commands).toEqual(
      new Set([
        "secrets_set",
        "secrets_get",
        "secrets_get_all",
        "secrets_delete",
      ]),
    );
    const elsewhere = vault.calls.filter((c) => c.service !== SERVICE);
    expect(new Set(elsewhere.map((c) => c.service))).toEqual(
      new Set([LEGACY_KEYRING_SERVICE]),
    );
    // Nothing is found there, so nothing is written or deleted there.
    expect(new Set(elsewhere.map((c) => c.cmd))).toEqual(
      new Set(["secrets_get_all"]),
    );
  });

  const OLD = LEGACY_KEYRING_SERVICE;
  const compat = "compat-e1-api-key";

  // Dev and stable builds share one login keychain, so the old entry must
  // survive the copy: deleting it would take the key from the other build.
  it("copies a key the forked app saved to hylla on first read, once, and keeps the old", async () => {
    vault.entries.set(vault.slot(OLD, openai), "sk-old");
    vault.entries.set(vault.slot(OLD, compat), "sk-compat");

    expect((await getAllKeys()).openai).toBe("sk-old");
    expect(await getAllCustomEndpointKeys([endpoint("e1")])).toEqual({
      e1: "sk-compat",
    });
    expect(vault.entries.get(vault.slot(SERVICE, openai))).toBe("sk-old");
    expect(vault.entries.get(vault.slot(SERVICE, compat))).toBe("sk-compat");
    expect(vault.entries.get(vault.slot(OLD, openai))).toBe("sk-old");
    expect(vault.entries.get(vault.slot(OLD, compat))).toBe("sk-compat");

    vault.calls.length = 0;
    expect((await getAllKeys()).openai).toBe("sk-old");
    expect(vault.calls.filter((c) => c.cmd !== "secrets_get_all")).toEqual([]);
  });

  it("copies an old key on a single-key read too, and keeps the old", async () => {
    vault.entries.set(vault.slot(OLD, openai), "sk-old");
    expect(await getKey("openai")).toBe("sk-old");
    expect(vault.entries.get(vault.slot(SERVICE, openai))).toBe("sk-old");
    expect(vault.entries.get(vault.slot(OLD, openai))).toBe("sk-old");
  });

  it("lets a key already on hylla win over an old one, and keeps the old", async () => {
    vault.entries.set(vault.slot(OLD, openai), "sk-old");
    vault.entries.set(vault.slot(SERVICE, openai), "sk-new");
    expect((await getAllKeys()).openai).toBe("sk-new");
    expect(vault.entries.get(vault.slot(SERVICE, openai))).toBe("sk-new");
    expect(vault.entries.get(vault.slot(OLD, openai))).toBe("sk-old");
  });

  it("never copies a cleared key back from the old service", async () => {
    vault.entries.set(vault.slot(OLD, openai), "sk-old");
    expect(await getKey("openai")).toBe("sk-old");
    await clearKey("openai");
    expect(await getKey("openai")).toBeNull();
    expect((await getAllKeys()).openai).toBeNull();
    expect(vault.entries.has(vault.slot(SERVICE, openai))).toBe(false);
    expect(toast.error).not.toHaveBeenCalled();
  });

  it("never copies back a key cleared after hylla already held one", async () => {
    vault.entries.set(vault.slot(OLD, openai), "sk-old");
    vault.entries.set(vault.slot(SERVICE, openai), "sk-new");
    expect(await getKey("openai")).toBe("sk-new");
    await clearKey("openai");
    expect(await getKey("openai")).toBeNull();
  });

  it("never deletes anything under the old service", async () => {
    vault.entries.set(vault.slot(OLD, openai), "sk-old");
    vault.entries.set(vault.slot(OLD, compat), "sk-compat");
    await getAllKeys();
    await getKey("openai");
    await getAllCustomEndpointKeys([endpoint("e1")]);
    expect(
      vault.calls.filter(
        (c) => c.service === OLD && c.cmd !== "secrets_get_all",
      ),
    ).toEqual([]);
  });

  it("keeps an old key where it is when the write under hylla fails", async () => {
    vault.entries.set(vault.slot(OLD, openai), "sk-old");
    vault.failures.set(`secrets_set:${SERVICE}`, new Error("locked"));
    await expect(getAllKeys()).rejects.toThrow("locked");
    expect(vault.entries.get(vault.slot(OLD, openai))).toBe("sk-old");
  });

  // A denied read of the old service says nothing about the current one, so it
  // is reported and the current keys still load; failing every read would lock
  // the user out of keys that are fine.
  it("reports a denied old service, and still reads the current keys", async () => {
    vault.entries.set(vault.slot(SERVICE, openai), "sk-new");
    vault.failures.set(`secrets_get_all:${OLD}`, new Error("denied"));
    expect((await getAllKeys()).openai).toBe("sk-new");
    expect(await getKey("openai")).toBe("sk-new");
    expect(toast.error.mock.calls.map((c) => c[1]?.id)).toContain(
      "keyring-legacy",
    );
    expect(String(toast.error.mock.calls[0]?.[0])).not.toContain("denied");
  });

  it("surfaces a failed read of hylla as an error, never as no key", async () => {
    vault.failures.set(`secrets_get:${SERVICE}`, new Error("keychain locked"));
    vault.failures.set(
      `secrets_get_all:${SERVICE}`,
      new Error("keychain locked"),
    );
    await expect(getKey("openai")).rejects.toBeInstanceOf(KeyringReadError);
    await expect(getAllKeys()).rejects.toBeInstanceOf(KeyringReadError);
    await expect(getCustomEndpointKey("e1")).rejects.toBeInstanceOf(
      KeyringReadError,
    );
    await expect(
      getAllCustomEndpointKeys([endpoint("e1")]),
    ).rejects.toBeInstanceOf(KeyringReadError);
  });

  it("reports a read failure short, with the cause behind Details", () => {
    reportKeyringError(new KeyringReadError(10, new Error("locked")));

    expect(toast.error.mock.calls.map((c) => c[0])).toEqual([
      "Saved API keys could not be read",
    ]);
    const opts = toast.error.mock.calls[0]?.[1];

    // RULE ZERO: the visible body is one short line, and it names the action.
    const description = String(opts?.description);
    expect(description).toBe("Open Settings to re-enter a key.");
    expect(description).not.toContain("locked");
    expect(description).not.toContain("keychain service");

    // The detail is not lost — it is one click away.
    expect(opts?.action?.label).toBe("Details");
    opts?.action?.onClick?.();
    expect(String(toast.error.mock.calls[1]?.[0])).toContain("locked");
  });

  it("never enumerates the accounts it asked for", async () => {
    vault.failures.set(
      `secrets_get_all:${SERVICE}`,
      new Error("keychain locked"),
    );
    const error = await getAllKeys().catch((e: unknown) => e);

    expect(error).toBeInstanceOf(KeyringReadError);
    expect(String(error)).not.toContain(openai);
    expect(String(error)).toContain("keychain locked");
  });

  it("collapses a repeated report into one toast", () => {
    reportKeyringError(new Error("locked"));
    reportKeyringError(new Error("locked"));
    expect(new Set(toast.error.mock.calls.map((c) => c[1]?.id))).toEqual(
      new Set(["keyring-read"]),
    );
  });

  it("does not blame the user's keychain for a defect of ours", () => {
    reportKeyringError(new KeyringContractError(13, [null]));
    reportKeyringError(new KeyringReadError(13, new Error("locked")));

    const [ours, theirs] = toast.error.mock.calls;
    expect(ours?.[0]).not.toBe(theirs?.[0]);
    expect(String(ours?.[1]?.id)).not.toBe(String(theirs?.[1]?.id));
    // Sending someone to re-enter a key they never lost is the misreport.
    expect(String(ours?.[1]?.description)).not.toContain("re-enter");
    expect(String(theirs?.[1]?.description)).toContain("re-enter");
  });

  it("rejects a failed DELETE instead of calling it already absent", async () => {
    vault.entries.set(vault.slot(SERVICE, openai), "sk-stored");
    vault.failures.set(
      `secrets_delete:${SERVICE}`,
      new Error("User interaction is not allowed."),
    );

    await expect(clearKey("openai")).rejects.toThrow(
      "User interaction is not allowed.",
    );
    // The secret is still there, which is why the caller may not repaint.
    expect(vault.entries.get(vault.slot(SERVICE, openai))).toBe("sk-stored");
  });

  it("reports a write failure without telling anyone to re-enter a key", () => {
    reportKeyringWriteError(new Error("User interaction is not allowed."));

    const opts = toast.error.mock.calls[0]?.[1];
    expect(toast.error.mock.calls[0]?.[0]).toBe(
      "Saved API key could not be changed",
    );
    expect(String(opts?.description)).not.toContain("re-enter");
    opts?.action?.onClick?.();
    expect(String(toast.error.mock.calls[1]?.[0])).toContain(
      "User interaction is not allowed.",
    );
  });

  it("reads absent, never failed, where there is no keychain host", async () => {
    inTauriHost(false);
    expect(await getKey("openai")).toBeNull();
    expect((await getAllKeys()).openai).toBeNull();
    expect(await getCustomEndpointKey("e1")).toBeNull();
    expect(vault.calls).toEqual([]);
  });

  it("refuses a WRITE where there is no keychain host", async () => {
    inTauriHost(false);
    await expect(setKey("openai", "sk-a")).rejects.toBeInstanceOf(
      KeychainUnavailable,
    );
    // A DELETE is a write. Returning normally here would report a removal that
    // never reached the keychain.
    await expect(clearKey("openai")).rejects.toBeInstanceOf(
      KeychainUnavailable,
    );
    await expect(clearCustomEndpointKey("e1")).rejects.toBeInstanceOf(
      KeychainUnavailable,
    );
    expect(vault.calls).toEqual([]);
  });

  it("refuses a DELETE on the shipped build, never reports it done", async () => {
    inTauriHost(true);
    // The value every shipped build declares, loaded fresh so it is read.
    vi.stubEnv("VITE_HYLLA_AI_CHAT", "off");
    vi.resetModules();
    const fresh = await import("./keyring");
    vi.stubEnv("VITE_HYLLA_AI_CHAT", "on");

    await expect(fresh.clearKey("openai")).rejects.toThrow(
      "the AI chat is not part of this build: refusing `secrets_delete`",
    );
    await expect(fresh.setKey("openai", "sk-a")).rejects.toThrow(
      "the AI chat is not part of this build: refusing `secrets_set`",
    );
    // A read never reaches the keychain either: no prompt, no key in memory.
    expect(await fresh.getKey("openai")).toBeNull();
    expect(vault.calls).toEqual([]);

    vi.resetModules();
  });

  it("calls a malformed batch answer ours, not the keychain's", async () => {
    vault.batch.answer = null;
    await expect(getAllKeys()).rejects.toBeInstanceOf(KeyringContractError);
  });

  it("refuses a batch answer with the wrong number of slots", async () => {
    // A SHORT array is the dangerous shape: `accounts.map((_, i) => answer[i])`
    // fills every missing slot with null, so a stored key reads as "no key".
    vault.entries.set(vault.slot(SERVICE, openai), "sk-stored");
    vault.batch.answer = ["sk-stored"];

    const error = await getAllKeys().catch((e: unknown) => e);
    expect(error).toBeInstanceOf(KeyringContractError);
    expect(String(error)).toContain("1 slots");

    // And a LONG one, so the guard is a range and not a one-sided bound.
    vault.batch.answer = new Array(64).fill(null);
    await expect(getAllKeys()).rejects.toBeInstanceOf(KeyringContractError);
  });
});
