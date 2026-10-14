import type { CloseInfo } from "@/lib/remote/frames";
import { RemoteError } from "@/lib/remote/rpcClient";

/**
 * The phone's declared redial schedule, seeded from
 * `mobile/src-tauri/defaults/phone-link.json` into the phone store and the
 * user's to edit there. Nothing here compiles a default: a store without them
 * says which setting is missing and the phone stops redialling on its own.
 */
export const RETRY_KEYS = {
  firstMs: "link.retry_first_ms",
  maxMs: "link.retry_max_ms",
  attempts: "link.retry_attempts",
} as const;

/** How long a link that looks up may take to answer before it counts as gone. */
export const ALIVE_KEY = "link.alive_check_ms";

/**
 * How often the phone looks at which of its networks reaches the desktop, so
 * leaving Wi-Fi or coming home redials at once. Seeded from
 * `mobile/src-tauri/defaults/phone-route.json`.
 */
export const PATH_KEY = "link.path_check_ms";

/**
 * Each key as the phone's copy names it. A key name is not something a reader
 * can act on, and the phone has no screen that sets these, so the words say
 * what the setting is rather than where it is stored.
 */
export const SETTING_WORDS: Record<string, string> = {
  [RETRY_KEYS.firstMs]: "the wait before the first retry",
  [RETRY_KEYS.maxMs]: "the longest wait between retries",
  [RETRY_KEYS.attempts]: "the number of retries",
  [ALIVE_KEY]: "the time a link check may take",
  [PATH_KEY]: "the time between network checks",
};

export type RetryPolicy = {
  /** Wait before the first redial after a drop. */
  firstMs: number;
  /** The waits double up to this. */
  maxMs: number;
  /** Failed redials in a row before the phone says it cannot reach the desktop. */
  attempts: number;
};

export type RetryDeclaration =
  | { ok: true; policy: RetryPolicy }
  | { ok: false; problem: string };

export type AliveDeclaration =
  | { ok: true; ms: number }
  | { ok: false; problem: string };

/**
 * The two bounds, READ APART. A spent redial budget and a link nobody checks are
 * different failures costing different things, so one unusable key may not
 * disarm the other half of the phone's recovery.
 */
export type LinkDeclaration = {
  retry: RetryDeclaration;
  alive: AliveDeclaration;
  /** How often the phone checks which network reaches the desktop. */
  path: AliveDeclaration;
};

type Bound = { ok: true; value: number } | { ok: false; problem: string };

function positiveWhole(get: (key: string) => unknown, key: string): Bound {
  const v = get(key);
  const words = SETTING_WORDS[key];
  if (v === undefined || v === null) {
    return { ok: false, problem: `${words} is not set` };
  }
  if (typeof v !== "number" || !Number.isSafeInteger(v) || v <= 0) {
    return { ok: false, problem: `${words} is not a whole number above 0` };
  }
  return { ok: true, value: v };
}

export function readAliveCheck(
  get: (key: string) => unknown,
): AliveDeclaration {
  const read = positiveWhole(get, ALIVE_KEY);
  return read.ok ? { ok: true, ms: read.value } : read;
}

export function readPathCheck(get: (key: string) => unknown): AliveDeclaration {
  const read = positiveWhole(get, PATH_KEY);
  return read.ok ? { ok: true, ms: read.value } : read;
}

/** Every key is a positive whole number, and the cap is never below the first wait. */
export function readRetryPolicy(
  get: (key: string) => unknown,
): RetryDeclaration {
  const policy: Partial<RetryPolicy> = {};
  for (const [field, key] of Object.entries(RETRY_KEYS) as [
    keyof RetryPolicy,
    string,
  ][]) {
    const read = positiveWhole(get, key);
    if (!read.ok) return read;
    policy[field] = read.value;
  }
  const whole = policy as RetryPolicy;
  if (whole.maxMs < whole.firstMs) {
    return {
      ok: false,
      problem: `${SETTING_WORDS[RETRY_KEYS.maxMs]} is shorter than ${SETTING_WORDS[RETRY_KEYS.firstMs]}`,
    };
  }
  return { ok: true, policy: whole };
}

/**
 * The wait before the next redial, given how many tries in a row have failed
 * (the drop itself counts as the first). `null` once the declared attempts are
 * spent: from there only the user, or the app coming back, dials again.
 */
export function retryDelay(
  policy: RetryPolicy,
  failures: number,
): number | null {
  if (failures < 1 || failures > policy.attempts) return null;
  return Math.min(policy.firstMs * 2 ** (failures - 1), policy.maxMs);
}

/**
 * The desktop answered no: it refused this phone, or paused every phone. A
 * pause is the owner's act and waits for a person. A refusal is uniform on the
 * wire, so the caller redials it within the declared bounds before believing it.
 */
export function refusedBy(close: CloseInfo | undefined): boolean {
  return close?.kind === "rejected" || close?.kind === "desktop-paused";
}

/**
 * Whether a call the link carried proves the desktop is still there. Any answer,
 * a refusal included, is the desktop answering; only the link reporting itself
 * gone is a dead link. Unbounded, and module-private for that reason: the suspend
 * this check exists to catch is exactly the case where no answer ever comes.
 */
function answers(call: () => Promise<unknown>): Promise<boolean> {
  return call().then(
    () => true,
    (e: unknown) => !(e instanceof RemoteError && e.kind === "disconnected"),
  );
}

/**
 * Whether a link that looks up still reaches the desktop, inside the declared
 * bound. iOS suspends the app with its socket open, and a socket the network
 * dropped meanwhile reads as idle rather than failed; only a round trip inside a
 * bound tells them apart.
 */
export function answersWithin(
  call: () => Promise<unknown>,
  ms: number,
): Promise<boolean> {
  return new Promise((resolve) => {
    const timer = setTimeout(() => resolve(false), ms);
    void answers(call).then((alive) => {
      clearTimeout(timer);
      resolve(alive);
    });
  });
}
