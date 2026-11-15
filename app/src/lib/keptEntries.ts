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

/** `was` when it holds exactly `now`'s members, else a copy of `now`. */
export function keptSet<T>(
  was: ReadonlySet<T>,
  now: ReadonlySet<T>,
): ReadonlySet<T> {
  const same = was.size === now.size && [...now].every((v) => was.has(v));
  return same ? was : new Set(now);
}
