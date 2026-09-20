import { type InvokeArgs, invoke as tauriInvoke } from "@tauri-apps/api/core";
import { toast } from "sonner";
import {
  type CustomEndpoint,
  getProvider,
  KEYRING_SERVICE,
  PROVIDERS,
  type ProviderId,
  providerSupportsKey,
} from "../config";
import { AI_CHAT_ON_THIS_BUILD, AiChatUnavailable } from "./availability";

function invoke<T>(cmd: string, args: InvokeArgs): Promise<T> {
  if (!AI_CHAT_ON_THIS_BUILD) return Promise.reject(new AiChatUnavailable(cmd));
  return tauriInvoke<T>(cmd, args);
}

export type ProviderKeys = Record<ProviderId, string | null>;
export type CustomEndpointKeys = Record<string, string | null>;

export const EMPTY_PROVIDER_KEYS: ProviderKeys = {
  openai: null,
  anthropic: null,
  google: null,
  xai: null,
  cerebras: null,
  groq: null,
  deepseek: null,
  mistral: null,
  openrouter: null,
  "openai-compatible": null,
  lmstudio: null,
  mlx: null,
  ollama: null,
};

function describe(cause: unknown): string {
  return cause instanceof Error ? cause.message : String(cause);
}

/**
 * The keychain answered with a failure rather than "no such item". Thrown so
 * a locked or broken keychain is never shown as "no key saved".
 */
export class KeyringReadError extends Error {
  override readonly name = "KeyringReadError";

  constructor(
    readonly accounts: string,
    cause: unknown,
  ) {
    super(
      `could not read saved API key "${accounts}" from keychain service "${KEYRING_SERVICE}": ${describe(cause)}`,
    );
  }
}

/** Every caller of a keyring read routes its rejection here. */
export function reportKeyringError(error: unknown): void {
  toast.error("Saved API keys could not be read", {
    description: describe(error),
  });
}

function present(v: string | null | undefined): string | null {
  return v && v.length > 0 ? v : null;
}

async function readKey(account: string): Promise<string | null> {
  if (!AI_CHAT_ON_THIS_BUILD) return null;
  try {
    return present(
      await invoke<string | null>("secrets_get", {
        service: KEYRING_SERVICE,
        account,
      }),
    );
  } catch (cause) {
    throw new KeyringReadError(account, cause);
  }
}

async function readKeys(accounts: string[]): Promise<(string | null)[]> {
  if (!AI_CHAT_ON_THIS_BUILD) return accounts.map(() => null);
  try {
    const results = await invoke<(string | null)[]>("secrets_get_all", {
      service: KEYRING_SERVICE,
      accounts,
    });
    return accounts.map((_, i) => present(results[i]));
  } catch (cause) {
    throw new KeyringReadError(accounts.join(", "), cause);
  }
}

export async function getKey(provider: ProviderId): Promise<string | null> {
  if (!providerSupportsKey(provider)) return null;
  return readKey(getProvider(provider).keyringAccount);
}

export async function setKey(provider: ProviderId, key: string): Promise<void> {
  if (!providerSupportsKey(provider)) {
    throw new Error(`${provider} does not use an API key`);
  }
  const trimmed = key.trim();
  if (!trimmed) throw new Error("API key is empty");
  await invoke("secrets_set", {
    service: KEYRING_SERVICE,
    account: getProvider(provider).keyringAccount,
    password: trimmed,
  });
}

async function clearAccount(account: string): Promise<void> {
  if (!AI_CHAT_ON_THIS_BUILD) return;
  try {
    await invoke("secrets_delete", { service: KEYRING_SERVICE, account });
  } catch {
    // already absent — fine
  }
}

export async function clearKey(provider: ProviderId): Promise<void> {
  if (!providerSupportsKey(provider)) return;
  await clearAccount(getProvider(provider).keyringAccount);
}

export async function getAllKeys(): Promise<ProviderKeys> {
  const out = { ...EMPTY_PROVIDER_KEYS };
  const need = PROVIDERS.filter((p) => providerSupportsKey(p.id));
  const values = await readKeys(need.map((p) => p.keyringAccount));
  need.forEach((p, i) => {
    out[p.id] = values[i] ?? null;
  });
  return out;
}

export function hasAnyKey(keys: ProviderKeys): boolean {
  return PROVIDERS.some((p) => providerSupportsKey(p.id) && !!keys[p.id]);
}

function compatKeyringAccount(endpointId: string): string {
  return `compat-${endpointId}-api-key`;
}

export async function getCustomEndpointKey(
  endpointId: string,
): Promise<string | null> {
  return readKey(compatKeyringAccount(endpointId));
}

export async function setCustomEndpointKey(
  endpointId: string,
  key: string,
): Promise<void> {
  const trimmed = key.trim();
  if (!trimmed) throw new Error("API key is empty");
  await invoke("secrets_set", {
    service: KEYRING_SERVICE,
    account: compatKeyringAccount(endpointId),
    password: trimmed,
  });
}

export async function clearCustomEndpointKey(
  endpointId: string,
): Promise<void> {
  await clearAccount(compatKeyringAccount(endpointId));
}

export async function getAllCustomEndpointKeys(
  endpoints: readonly CustomEndpoint[],
): Promise<CustomEndpointKeys> {
  if (endpoints.length === 0) return {};
  const values = await readKeys(
    endpoints.map((e) => compatKeyringAccount(e.id)),
  );
  const out: CustomEndpointKeys = {};
  endpoints.forEach((e, i) => {
    out[e.id] = values[i] ?? null;
  });
  return out;
}
