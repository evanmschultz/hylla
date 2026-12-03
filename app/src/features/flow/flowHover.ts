/**
 * The hover box's timing and gate: which pointers hover, how long one rests
 * before the box shows, and what ends it. No DOM; the timer is the page's
 * own, read when a rest starts, so a test's fake timers run it.
 *
 * A pointer that rests on a box for {@link HOVER_REST_MS} shows a still box
 * of information beside it. Only a mouse or a pen hovers, whatever the
 * device: an iPad's trackpad reports a mouse, a finger reports touch and
 * never hovers. Keyboard focus on a box rests the same way. Moving on the
 * same box keeps its rest; another box starts the rest again and hides the
 * box shown before at once. The hover box moves nothing and picks nothing:
 * what it changes is told to the caller only.
 */

/** How long a pointer rests on a box before its hover box shows, in ms. */
export const HOVER_REST_MS = 100;

/**
 * Where a hover box of `size` stands beside `target` inside a `room` that
 * starts at 0, 0: after it, else before it, else below or above it, on the
 * first side where it fits whole with `gap` to spare; held inside the room
 * by its size, so it never covers its target where the room allows.
 */
export function hoverPlace(
  target: {
    readonly left: number;
    readonly top: number;
    readonly right: number;
    readonly bottom: number;
  },
  size: { readonly w: number; readonly h: number },
  room: { readonly w: number; readonly h: number },
  gap: number,
): { left: number; top: number } {
  const { w, h } = size;
  const clamp = (v: number, free: number) =>
    Math.max(gap, Math.min(v, free - gap));
  const left = clamp(target.left, room.w - w);
  const top = clamp(target.top, room.h - h);
  const sides = [
    { left: target.right + gap, top },
    { left: target.left - gap - w, top },
    { left, top: target.bottom + gap },
    { left, top: target.top - gap - h },
  ];
  const fits = (s: { left: number; top: number }) =>
    s.left >= gap &&
    s.left + w <= room.w - gap &&
    s.top >= gap &&
    s.top + h <= room.h - gap;
  const side = sides.find(fits) ?? sides[0];
  return {
    left: clamp(side.left, room.w - w),
    top: clamp(side.top, room.h - h),
  };
}

/**
 * Whether an Esc key `event` is the shown hover box's to end: nothing took
 * it yet, no input method composes with it, the surface `host` is in sight,
 * and the keys are on the surface, on the view's own surface around it
 * (`data-feature-surface`), or on nothing. An Esc from anywhere else (a
 * field, a dialog, a menu, another tab) belongs to what holds the keys.
 */
export function hoverTakesEsc(
  event: KeyboardEvent,
  host: Element | null,
): boolean {
  if (event.key !== "Escape" || event.defaultPrevented) return false;
  // Some browsers mark the Esc that ends a composition only by keyCode 229.
  if (event.isComposing || event.keyCode === 229) return false;
  if (host === null || !host.isConnected) return false;
  if (host.closest('[aria-hidden="true"], [hidden], [inert]') !== null)
    return false;
  const style = getComputedStyle(host);
  if (style.visibility === "hidden" || style.display === "none") return false;
  const from =
    event.target instanceof Element ? event.target : document.activeElement;
  if (
    from === null ||
    from === document.body ||
    from === document.documentElement
  )
    return true;
  if (host.contains(from)) return true;
  return host.parentElement?.closest("[data-feature-surface]") === from;
}

/** Whether a pointer of this type hovers: a mouse or a pen does, a finger never. */
export function hoversWith(pointerType: string): boolean {
  return pointerType === "mouse" || pointerType === "pen";
}

export interface FlowHover {
  /** A pointer of this type is on this box now. */
  rest(id: string, pointerType: string): void;
  /** This box has the keys now. */
  focus(id: string): void;
  /** Ends the rest and hides the box shown, if any. */
  clear(): void;
  /** The box the rest runs for or the box shows, or null. */
  over(): string | null;
}

/**
 * A hover that calls `onChange` with the box's id when its rest is done, and
 * with null when a shown box goes. A clear with nothing shown tells nothing.
 */
export function createFlowHover(
  onChange: (id: string | null) => void,
): FlowHover {
  let over: string | null = null;
  let shown = false;
  let timer: ReturnType<typeof setTimeout> | null = null;

  const stop = () => {
    if (timer !== null) clearTimeout(timer);
    timer = null;
  };
  const clear = () => {
    stop();
    over = null;
    if (!shown) return;
    shown = false;
    onChange(null);
  };
  const start = (id: string) => {
    if (id === over) return;
    clear();
    over = id;
    timer = setTimeout(() => {
      timer = null;
      shown = true;
      onChange(id);
    }, HOVER_REST_MS);
  };

  return {
    rest(id, pointerType) {
      if (hoversWith(pointerType)) start(id);
    },
    focus: start,
    clear,
    over: () => over,
  };
}
