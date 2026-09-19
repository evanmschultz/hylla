import { beforeEach, describe, expect, it, vi } from "vitest";

// In-memory stand-in for the `secrets_*` commands: the real Keychain is never
// reached, because every keyring call crosses this one invoke seam.
const vault = vi.hoisted(() => {
  const entries = new Map<string, string>();
  const failures = new Map<string, Error>();
  const calls: { cmd: string; service: string; account?: unknown }[] = [];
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
  return { entries, failures, calls, slot, handle };
});

const toast = vi.hoisted(() => ({ error: vi.fn(), info: vi.fn() }));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args: Record<string, unknown>) =>
    vault.handle(cmd, args),
}));
vi.mock("sonner", () => ({ toast }));

import { getProvider } from "../config";
import {
  clearCustomEndpointKey,
  clearKey,
  getAllCustomEndpointKeys,
  getAllKeys,
  getCustomEndpointKey,
  getKey,
  KeyringReadError,
  reportKeyringError,
  setCustomEndpointKey,
  setKey,
} from "./keyring";

const SERVICE = "hylla";
const openai = getProvider("openai").keyringAccount;
const endpoint = (id: string) =>
  ({ id }) as Parameters<typeof getAllCustomEndpointKeys>[0][number];

beforeEach(() => {
  vault.entries.clear();
  vault.failures.clear();
  vault.calls.length = 0;
  toast.error.mockClear();
  toast.info.mockClear();
});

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

  it("names only the hylla service on every keychain call", async () => {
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
    expect(vault.calls.filter((c) => c.service !== SERVICE)).toEqual([]);
    expect(vault.calls.some((c) => c.service === "terax-ai")).toBe(false);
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

  it("reports a read failure to the user with its cause", () => {
    reportKeyringError(new KeyringReadError("a", new Error("locked")));
    expect(toast.error.mock.calls.map((c) => c[0])).toEqual([
      "Saved API keys could not be read",
    ]);
    expect(String(toast.error.mock.calls[0]?.[1]?.description)).toContain(
      "locked",
    );
  });
});
