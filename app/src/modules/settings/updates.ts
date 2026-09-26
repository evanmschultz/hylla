import { invoke } from "@tauri-apps/api/core";

/** One list per key feeds the picker and the check, so what is offered is what is accepted. */
export const UPDATE_MODES = ["auto", "ask", "manual", "off"] as const;
export const UPDATE_CHANNELS = ["stable", "beta", "dev"] as const;
export const UPDATE_APPLY = ["now", "on_quit", "when_idle"] as const;

export type UpdateMode = (typeof UPDATE_MODES)[number];
export type UpdateChannel = (typeof UPDATE_CHANNELS)[number];
export type UpdateApply = (typeof UPDATE_APPLY)[number];

export type UpdatePrefs = {
  updateMode: UpdateMode;
  updateChannel: UpdateChannel;
  updateApply: UpdateApply;
};

/** Shipped values, each one the user can change. */
export const UPDATE_DEFAULTS: UpdatePrefs = {
  updateMode: "ask",
  updateChannel: "stable",
  updateApply: "on_quit",
};

export const UPDATE_KEYS = {
  updateMode: "updates.mode",
  updateChannel: "updates.channel",
  updateApply: "updates.apply",
} as const satisfies Record<keyof UpdatePrefs, string>;

const DECLARED: { [K in keyof UpdatePrefs]: readonly UpdatePrefs[K][] } = {
  updateMode: UPDATE_MODES,
  updateChannel: UPDATE_CHANNELS,
  updateApply: UPDATE_APPLY,
};

export class UndeclaredUpdateValue extends Error {
  readonly key: string;
  readonly value: unknown;

  constructor(pref: keyof UpdatePrefs, value: unknown) {
    const key = UPDATE_KEYS[pref];
    super(
      `${key} is ${JSON.stringify(value) ?? String(value)}. Use one of: ${DECLARED[pref].join(", ")}.`,
    );
    this.name = "UndeclaredUpdateValue";
    this.key = key;
    this.value = value;
  }
}

export function isDeclared<K extends keyof UpdatePrefs>(
  pref: K,
  value: unknown,
): value is UpdatePrefs[K] {
  return (DECLARED[pref] as readonly unknown[]).includes(value);
}

/** Throws rather than store a value no code knows how to act on. */
export function checkUpdateValue<K extends keyof UpdatePrefs>(
  pref: K,
  value: unknown,
): UpdatePrefs[K] {
  if (!isDeclared(pref, value)) throw new UndeclaredUpdateValue(pref, value);
  return value;
}

/** Per setting, a stored value no code knows, until the user picks a declared one. */
export type UpdateFaults = Partial<Record<keyof UpdatePrefs, string>>;

export type ReadUpdates = {
  prefs: UpdatePrefs;
  /** Shown to the user; the shipped value runs meanwhile. */
  faults: UpdateFaults;
};

export function readUpdatePrefs(get: (key: string) => unknown): ReadUpdates {
  const prefs = { ...UPDATE_DEFAULTS };
  const faults: UpdateFaults = {};
  for (const pref of Object.keys(UPDATE_KEYS) as (keyof UpdatePrefs)[]) {
    const stored = get(UPDATE_KEYS[pref]);
    if (stored === undefined) continue;
    if (isDeclared(pref, stored)) {
      (prefs as Record<string, unknown>)[pref] = stored;
    } else {
      faults[pref] = new UndeclaredUpdateValue(pref, stored).message;
    }
  }
  return { prefs, faults };
}

/** The same object when `pref` carries no fault. */
export function withoutFault(faults: UpdateFaults, pref: string): UpdateFaults {
  if (!(pref in faults)) return faults;
  const next = { ...faults };
  delete next[pref as keyof UpdatePrefs];
  return next;
}

/** Whether a downloaded update may be applied at this moment. */
export function mayApplyUpdate(
  apply: UpdateApply,
  now: { idle: boolean; quitting: boolean },
): boolean {
  switch (apply) {
    case "now":
      return true;
    case "on_quit":
      return now.quitting;
    case "when_idle":
      return now.idle || now.quitting;
  }
}

/** No terminal has a job in the foreground. */
export function terminalsIdle(): Promise<boolean> {
  return invoke<boolean>("pty_idle");
}
