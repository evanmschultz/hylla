import { isTauriRuntime } from "@/lib/hylla/transport";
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

/**
 * A keychain exists only where a Tauri host answers `secrets_*`. A browser tab
 * — the Vite dev server, the Playwright tier — has none, so it holds no key
 * either: "absent" is the true answer there, not "unreadable". Only READS take
 * this shortcut; every write, DELETE included, still goes through
 * {@link invoke} and rejects, so no write is silently dropped.
 */
function keychainHost(): boolean {
  return AI_CHAT_ON_THIS_BUILD && isTauriRuntime();
}

export class KeychainUnavailable extends Error {
  override readonly name = "KeychainUnavailable";

  constructor(readonly command: string) {
    super(`no keychain host in this runtime: refusing \`${command}\``);
  }
}

function invoke<T>(cmd: string, args: InvokeArgs): Promise<T> {
  if (!AI_CHAT_ON_THIS_BUILD) return Promise.reject(new AiChatUnavailable(cmd));
  if (!isTauriRuntime()) return Promise.reject(new KeychainUnavailable(cmd));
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
 *
 * Carries the REQUESTED account count, never the account list: a batch read is
 * one call that either worked or did not — the host short-circuits on the first
 * unreadable account — so the count sizes the request and says nothing about how
 * many keys exist. No field here can hold a key value.
 */
export class KeyringReadError extends Error {
  override readonly name = "KeyringReadError";

  constructor(
    readonly accounts: number,
    cause: unknown,
  ) {
    super(
      `keychain service "${KEYRING_SERVICE}" failed a read of ${accounts} account(s): ${describe(cause)}`,
    );
  }
}

/**
 * The host answered `secrets_get_all` with something other than one slot per
 * requested account. Ours to fix, never the user's keychain — split out so a
 * defect on this side is never reported as a keychain failure.
 */
export class KeyringContractError extends Error {
  override readonly name = "KeyringContractError";

  constructor(requested: number, answer: unknown) {
    super(
      `secrets_get_all answered ${Array.isArray(answer) ? `${answer.length} slots` : typeof answer} for ${requested} accounts`,
    );
  }
}

function detailsAction(detail: string): {
  label: string;
  onClick: () => void;
} {
  return {
    label: "Details",
    onClick: () =>
      toast.error(detail, { id: "keyring-detail", duration: 30_000 }),
  };
}

/**
 * Every caller of a keyring read routes its rejection here.
 *
 * RULE ZERO: the first line is the whole message, the second is the one thing
 * to do, and the internals sit behind `Details` for whoever wants them. The
 * stable id collapses React's double-mount into one toast.
 *
 * {@link KeyringContractError} gets its OWN wording because it is OUR defect,
 * not the user's keychain: telling someone to re-enter a key they never lost
 * sends them to fix the one thing that is not broken.
 */
export function reportKeyringError(error: unknown): void {
  const detail = describe(error);
  if (error instanceof KeyringContractError) {
    toast.error("Hylla could not read its own key store", {
      id: "keyring-contract",
      description: "Your saved keys are untouched. This one is ours to fix.",
      action: detailsAction(detail),
    });
    return;
  }
  toast.error("Saved API keys could not be read", {
    id: "keyring-read",
    description: "Open Settings to re-enter a key.",
    action: detailsAction(detail),
  });
}

/**
 * A keychain WRITE — save or remove — failed. Separate from the read report
 * because the state it leaves behind is different: the key on the keychain is
 * whatever it was, so "re-enter it" is the wrong instruction.
 */
export function reportKeyringWriteError(error: unknown): void {
  toast.error("Saved API key could not be changed", {
    id: "keyring-write",
    description: "Your keychain is unchanged. Try again.",
    action: detailsAction(describe(error)),
  });
}

function present(v: string | null | undefined): string | null {
  return v && v.length > 0 ? v : null;
}

async function readService(
  service: string,
  accounts: string[],
): Promise<(string | null)[]> {
  // The `try` wraps the CALL alone. Wrapping the unpacking below turned a
  // TypeError of ours into "your keychain could not be read".
  let answer: (string | null)[];
  try {
    answer = await invoke<(string | null)[]>("secrets_get_all", {
      service,
      accounts,
    });
  } catch (cause) {
    throw new KeyringReadError(accounts.length, cause);
  }
  if (!Array.isArray(answer) || answer.length !== accounts.length) {
    throw new KeyringContractError(accounts.length, answer);
  }
  return accounts.map((_, i) => present(answer[i]));
}

/** The forked app's keychain service. Read only to move keys off it. */
export const LEGACY_KEYRING_SERVICE = "terax-ai";

/**
 * The old service could not be read. Reported, never thrown: the keys already
 * on the current service are unaffected and must still load.
 */
function reportLegacyKeyringError(error: KeyringReadError): void {
  toast.error("Keys from the old app could not be read", {
    id: "keyring-legacy",
    description: "Your current keys still work.",
    action: detailsAction(describe(error)),
  });
}

/**
 * Copies every key the forked app saved for `accounts` onto the current
 * service when the current service has none. The old entry is never deleted:
 * dev and stable builds share one login keychain, so a delete here would take
 * the key from the other build. A key already on the current service wins.
 */
async function carryLegacyKeys(
  accounts: string[],
  current: (string | null)[],
): Promise<(string | null)[]> {
  let legacy: (string | null)[];
  try {
    legacy = await readService(LEGACY_KEYRING_SERVICE, accounts);
  } catch (error) {
    if (!(error instanceof KeyringReadError)) throw error;
    reportLegacyKeyringError(error);
    return current;
  }
  const out = [...current];
  if (legacy.every((old) => old == null)) return out;
  const copied = await readService(KEYRING_SERVICE, accounts.map(copiedMarker));
  for (const [i, account] of accounts.entries()) {
    const old = legacy[i];
    if (old == null || copied[i] != null) continue;
    if (out[i] == null) {
      await invoke("secrets_set", {
        service: KEYRING_SERVICE,
        account,
        password: old,
      });
      out[i] = old;
    }
    await invoke("secrets_set", {
      service: KEYRING_SERVICE,
      account: copiedMarker(account),
      password: "1",
    });
  }
  return out;
}

/**
 * Marks an account whose legacy key was already taken, so a key the user later
 * clears is never copied back. It lives beside the key under the current
 * service: the keychain is the only durable store this module reaches, and the
 * legacy entry it guards is never touched.
 */
function copiedMarker(account: string): string {
  return `legacy-copied:${account}`;
}

async function readKeys(accounts: string[]): Promise<(string | null)[]> {
  if (!keychainHost()) return accounts.map(() => null);
  const current = await readService(KEYRING_SERVICE, accounts);
  return carryLegacyKeys(accounts, current);
}

async function readKey(account: string): Promise<string | null> {
  if (!keychainHost()) return null;
  let answer: string | null;
  try {
    answer = await invoke<string | null>("secrets_get", {
      service: KEYRING_SERVICE,
      account,
    });
  } catch (cause) {
    throw new KeyringReadError(1, cause);
  }
  const [value] = await carryLegacyKeys([account], [present(answer)]);
  return value ?? null;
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

/**
 * A delete REJECTS on failure. The host already maps "no such item" to success
 * (`secrets.rs` matches `keyring::Error::NoEntry` to `Ok`), so every rejection
 * that reaches here is a real failure — and swallowing it lets the UI mark a
 * key gone while the secret is still on the keychain. There is no early return
 * for a build without chat either: returning normally would report a delete
 * that never happened, which is the same misreport one level up.
 */
async function clearAccount(account: string): Promise<void> {
  await invoke("secrets_delete", { service: KEYRING_SERVICE, account });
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
