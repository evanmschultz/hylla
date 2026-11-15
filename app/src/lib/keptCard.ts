/**
 * A card read again comes as new objects throughout, though most of it is
 * unchanged: a view compares what it draws from by identity, so every
 * comment would draw again for nothing. `keptCard` hands back the read with
 * each part equal to the held one replaced by the held part.
 */

/** A list item with an id is matched to the held item of the same id. */
function idOf(item: unknown): string | undefined {
  if (typeof item !== "object" || item === null) return undefined;
  const id = (item as { id?: unknown }).id;
  return typeof id === "string" ? id : undefined;
}

function isPlain(v: unknown): v is Record<string, unknown> {
  if (typeof v !== "object" || v === null) return false;
  const proto = Object.getPrototypeOf(v);
  return proto === Object.prototype || proto === null;
}

function keptList(was: readonly unknown[], now: readonly unknown[]): unknown {
  const byId = new Map<string, unknown>();
  for (const item of was) {
    const id = idOf(item);
    if (id !== undefined) byId.set(id, item);
  }
  let same = was.length === now.length;
  const out = now.map((item, i) => {
    const id = idOf(item);
    const held = id === undefined ? was[i] : byId.get(id);
    const v = kept(held, item);
    if (!Object.is(v, was[i])) same = false;
    return v;
  });
  return same ? was : out;
}

function keptFields(
  was: Record<string, unknown>,
  now: Record<string, unknown>,
): unknown {
  const keys = Object.keys(now);
  let same = keys.length === Object.keys(was).length;
  const out: Record<string, unknown> = {};
  for (const k of keys) {
    // Set on `out`, this key would change its prototype.
    if (k === "__proto__") return now;
    const held = Object.getOwnPropertyDescriptor(was, k) !== undefined;
    const v = held ? kept(was[k], now[k]) : now[k];
    if (!held || !Object.is(v, was[k])) same = false;
    out[k] = v;
  }
  return same ? was : out;
}

/**
 * `now`, with every array and plain object in it equal to its counterpart
 * in `was` replaced by that counterpart: `was` itself when they are equal
 * throughout. Lists follow `now` exactly, in order, additions and removals;
 * an item with an `id` is compared to the held item of that id, any other to
 * the held item at its place. Anything else (a class instance, a function)
 * is `now`'s own unless it is the very same value, so nothing kept is ever
 * stale. One pass over `now`, comparing values, never serializing them.
 */
export function kept<T>(was: unknown, now: T): T {
  if (Object.is(was, now)) return now;
  if (Array.isArray(now))
    return (Array.isArray(was) ? keptList(was, now) : now) as T;
  if (isPlain(now) && isPlain(was)) return keptFields(was, now) as T;
  return now;
}

/** Card `now` as just read, sharing what is unchanged with `held`. */
export function keptCard<T extends object>(held: T | undefined, now: T): T {
  return held === undefined ? now : kept(held, now);
}
