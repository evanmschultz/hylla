/**
 * A state handed to a view keeps the very map or set it held before when the
 * entries are the same: a view compares what it draws from by identity, so a
 * copy with nothing new in it would draw it again for nothing.
 */

/** `was` when it holds exactly `now`'s entries, else a copy of `now`. */
export function keptMap<K, V>(
  was: ReadonlyMap<K, V>,
  now: ReadonlyMap<K, V>,
): ReadonlyMap<K, V> {
  const same =
    was.size === now.size &&
    [...now].every(([k, v]) => was.has(k) && Object.is(was.get(k), v));
  return same ? was : new Map(now);
}

/** `was` when it holds the very items of `now`, in order, else `now`. */
export function keptItems<T>(
  was: readonly T[],
  now: readonly T[],
): readonly T[] {
  const same =
    was.length === now.length && now.every((v, i) => Object.is(was[i], v));
  return same ? was : now;
}

/** `was` when it holds exactly `now`'s members, else a copy of `now`. */
export function keptSet<T>(
  was: ReadonlySet<T>,
  now: ReadonlySet<T>,
): ReadonlySet<T> {
  const same = was.size === now.size && [...now].every((v) => was.has(v));
  return same ? was : new Set(now);
}
