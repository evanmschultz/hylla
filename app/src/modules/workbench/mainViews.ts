/**
 * The main area as data: which views are open there, left to right, and which
 * are folded to their edge. Pure, so every rule below is unit-tested once and
 * the shell only renders the result.
 */

/** The tab stack: terminals, editors, previews. Always open; never folded. */
export const TABS_VIEW = "terminal";

export type MainViews = {
  /** Left to right. Always holds {@link TABS_VIEW} exactly once. */
  order: string[];
  /** Folded to their edge. A subset of `order`, never {@link TABS_VIEW}. */
  minimized: string[];
};

export const DEFAULT_MAIN: MainViews = { order: [TABS_VIEW], minimized: [] };

/**
 * The name a view's width is kept under, with the rest of the layout
 * (`ui.workbench`), so it outlives the panel shell, which is re-created when
 * a view moves across the tab stack, a restart and an update: a row an
 * earlier build saved names each width by this key.
 */
export function sizeKey(id: string): string {
  return `main-${id}`;
}

function unique(ids: readonly string[]): string[] {
  return [...new Set(ids)];
}

/**
 * Whatever was stored, made valid against the views that can open here:
 * unknown ids dropped, the tab stack present, folds only on open views.
 */
export function resolveMain(
  stored: { order?: unknown; minimized?: unknown } | null | undefined,
  canOpen: (id: string) => boolean,
): MainViews {
  const strings = (v: unknown) =>
    Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
  const order = unique(strings(stored?.order)).filter(
    (id) => id === TABS_VIEW || canOpen(id),
  );
  if (!order.includes(TABS_VIEW)) order.unshift(TABS_VIEW);
  const minimized = unique(strings(stored?.minimized)).filter(
    (id) => id !== TABS_VIEW && order.includes(id),
  );
  return { order, minimized };
}

/** Opens `id` to the right of everything, or unfolds it where it already is. */
export function openView(m: MainViews, id: string): MainViews {
  return {
    order: m.order.includes(id) ? m.order : [...m.order, id],
    minimized: m.minimized.filter((v) => v !== id),
  };
}

/** Takes `id` out of the main area. The tab stack never leaves. */
export function closeView(m: MainViews, id: string): MainViews {
  if (id === TABS_VIEW) return m;
  return {
    order: m.order.filter((v) => v !== id),
    minimized: m.minimized.filter((v) => v !== id),
  };
}

/** Moves `id` one place left (-1) or right (+1); no-op at an end. */
export function moveView(m: MainViews, id: string, by: -1 | 1): MainViews {
  const at = m.order.indexOf(id);
  const to = at + by;
  if (at < 0 || to < 0 || to >= m.order.length) return m;
  return swapViews(m, id, m.order[to]);
}

/** Swaps the places of two open views. */
export function swapViews(m: MainViews, a: string, b: string): MainViews {
  const i = m.order.indexOf(a);
  const j = m.order.indexOf(b);
  if (i < 0 || j < 0 || i === j) return m;
  const order = [...m.order];
  [order[i], order[j]] = [order[j], order[i]];
  return { ...m, order };
}

export function minimizeView(m: MainViews, id: string): MainViews {
  if (id === TABS_VIEW || !m.order.includes(id) || m.minimized.includes(id))
    return m;
  return { ...m, minimized: [...m.minimized, id] };
}

export function restoreView(m: MainViews, id: string): MainViews {
  if (!m.minimized.includes(id)) return m;
  return { ...m, minimized: m.minimized.filter((v) => v !== id) };
}

export function isOpen(m: MainViews, id: string): boolean {
  return m.order.includes(id);
}
