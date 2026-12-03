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
