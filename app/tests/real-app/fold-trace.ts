export type FoldSample = {
  source: string;
  at: number;
  rafTime: number | null;
  viewport: number;
  panelWidth: number;
  cardId: string | null;
  expanded: boolean;
  folded: boolean;
  affordance: boolean;
  targets: number;
  animations: {
    name: string;
    state: string;
    time: number | null;
    transform: string;
  }[];
  faults: string[];
};

export type FoldTrace = {
  samples: FoldSample[];
  ticks: { raf: number; resize: number; timer: number };
  gaps: { source: string; milliseconds: number }[];
};

/** Self-contained because the native driver sends this function into WebKit. */
export function armFoldTrace(foldBarFaults: () => string[]) {
  const previousTrace = (
    window as unknown as { foldTrace?: { stop: () => unknown } }
  ).foldTrace;
  previousTrace?.stop();
  const samples: FoldSample[] = [];
  const errors: unknown[] = [];
  let running = true;
  let frame = 0;
  let timer: ReturnType<typeof setInterval> | undefined;
  let observer: ResizeObserver | undefined;
  const dispose = () => {
    running = false;
    cancelAnimationFrame(frame);
    clearInterval(timer);
    observer?.disconnect();
    document.removeEventListener("animationstart", entrance);
  };
  const ticks = { raf: 0, resize: 0, timer: 0 };
  const last = new Map<string, number>();
  const gaps: FoldTrace["gaps"] = [];
  const animations = new Set<Animation>();
  const expectedCardId = document
    .querySelector(
      'aside[data-sidebar-group="Hylla"] [data-testid="kanban-card-detail"]',
    )
    ?.getAttribute("data-card-id");
  const shown = (el: Element) => {
    const r = el.getBoundingClientRect();
    return (
      r.width > 1 &&
      r.height > 1 &&
      el.checkVisibility({ visibilityProperty: true })
    );
  };
  const sample = (source: string, rafTime: number | null = null) => {
    const at = performance.now();
    const previous = last.get(source);
    if (previous !== undefined && at - previous > 50)
      gaps.push({ source, milliseconds: at - previous });
    last.set(source, at);
    const panel = document.querySelector('aside[data-sidebar-group="Hylla"]');
    const card = panel?.querySelector('[data-testid="kanban-card-detail"]');
    const folded = panel?.getAttribute("data-folded") === "true";
    const edge = panel?.querySelector<HTMLButtonElement>(
      'button[aria-label="Show Hylla"]',
    );
    const faults = foldBarFaults();
    const targets = [
      ...(card?.querySelectorAll("[data-fold-bar]") ?? []),
    ].filter(shown);
    for (const bar of targets) {
      const r = bar.getBoundingClientRect();
      if (r.left < -0.5 || r.right > innerWidth + 0.5)
        faults.push(
          `fold bar outside viewport: ${r.left}..${r.right} / ${innerWidth}`,
        );
      for (let up = bar.parentElement; up; up = up.parentElement) {
        const style = getComputedStyle(up);
        if (style.overflowX === "visible" && style.clipPath === "none")
          continue;
        const box = up.getBoundingClientRect();
        const left = box.left + up.clientLeft;
        const right = left + up.clientWidth;
        if (r.left < left - 0.5 || r.right > right + 0.5)
          faults.push(
            `fold bar clipped by ${up.tagName}: ${r.left}..${r.right} outside ${left}..${right}`,
          );
      }
    }
    const wrapper = panel?.firstElementChild;
    for (const a of wrapper?.getAnimations() ?? []) animations.add(a);
    const states = [...animations]
      .filter((a) => (a.effect as KeyframeEffect | null)?.target === wrapper)
      .map((a) => ({
        name: (a as CSSAnimation).animationName ?? "transition",
        state: a.playState,
        time: typeof a.currentTime === "number" ? a.currentTime : null,
        transform: wrapper ? getComputedStyle(wrapper).transform : "none",
      }));
    const expanded = !!card && !folded && shown(card);
    if (expanded && card?.getAttribute("data-card-id") !== expectedCardId)
      faults.push("expanded sidebar changed card identity");
    if (expanded && targets.length === 0)
      faults.push("expanded card lost all visible fold targets");
    const affordance =
      !!edge &&
      !edge.disabled &&
      shown(edge) &&
      (() => {
        const r = edge.getBoundingClientRect();
        const hit = document.elementFromPoint(
          r.left + r.width / 2,
          r.top + r.height / 2,
        );
        return (
          r.left >= 0 && r.right <= innerWidth && !!hit && edge.contains(hit)
        );
      })();
    if (folded && !affordance)
      faults.push("folded Hylla has no usable named Show Hylla button");
    if (!expanded && !folded)
      faults.push(
        "Hylla has neither the expanded card nor its folded affordance",
      );
    samples.push({
      source,
      at,
      rafTime,
      viewport: innerWidth,
      panelWidth: panel?.getBoundingClientRect().width ?? 0,
      cardId: card?.getAttribute("data-card-id") ?? null,
      expanded,
      folded,
      affordance,
      targets: targets.length,
      animations: states,
      faults,
    });
  };
  const record = (source: string, rafTime: number | null = null) => {
    try {
      sample(source, rafTime);
    } catch (cause) {
      errors.push(cause);
      dispose();
    }
  };
  const entrance = (event: AnimationEvent) => {
    const wrapper = document.querySelector(
      'aside[data-sidebar-group="Hylla"]',
    )?.firstElementChild;
    if (event.target === wrapper && running) record("animationstart");
  };
  document.addEventListener("animationstart", entrance);
  const raf = (time: number) => {
    if (!running) return;
    ticks.raf++;
    record("raf", time);
    if (running) frame = requestAnimationFrame(raf);
  };
  const api = {
    mark: (label: string) => sample(label),
    read: (): FoldTrace => {
      if (errors.length)
        throw new AggregateError(errors, "Fold recorder sampling failed");
      return { samples, ticks, gaps };
    },
    status: () => ({ running, ticks: { ...ticks } }),
    replay: () => {
      const panel = document.querySelector('aside[data-sidebar-group="Hylla"]');
      const wrapper = panel?.firstElementChild;
      const animation = [...animations]
        .reverse()
        .find((a) => (a.effect as KeyframeEffect | null)?.target === wrapper);
      if (!animation?.effect)
        throw new Error("No captured production sidebar entrance animation");
      const duration = Number(animation.effect.getComputedTiming().duration);
      if (!(duration > 0))
        throw new Error("Sidebar entrance has no finite positive duration");
      const time = animation.currentTime;
      const state = animation.playState;
      const replayErrors: unknown[] = [];
      try {
        animation.pause();
        // Time zero exercises the production -2.5rem keyframe, not a settled predicate.
        for (const progress of [0, 0.01, 0.25, 0.5, 0.75, 0.99]) {
          animation.currentTime = duration * progress;
          sample(`animation-${progress}`);
        }
      } catch (cause) {
        replayErrors.push(cause);
      } finally {
        try {
          animation.currentTime = time;
        } catch (cause) {
          replayErrors.push(
            new Error("Restore entrance animation time", { cause }),
          );
        }
        try {
          if (state === "running" || state === "finished") animation.play();
          else if (state === "idle") animation.cancel();
        } catch (cause) {
          replayErrors.push(
            new Error("Restore entrance animation playback", { cause }),
          );
          try {
            animation.cancel();
          } catch (cancelCause) {
            replayErrors.push(
              new Error("Cancel unrestored entrance animation", {
                cause: cancelCause,
              }),
            );
          }
        }
      }
      if (replayErrors.length) {
        dispose();
        throw new AggregateError(
          replayErrors,
          "Fold animation replay or restoration failed",
        );
      }
    },
    stop: () => {
      try {
        if (running) record("stopped");
      } finally {
        dispose();
      }
      return api.read();
    },
  };
  (window as unknown as { foldTrace: typeof api }).foldTrace = api;
  try {
    observer = new ResizeObserver(() => {
      if (!running) return;
      ticks.resize++;
      record("resize");
    });
    observer.observe(document.documentElement);
    for (const el of document.querySelectorAll(
      "[data-panel], aside[data-sidebar-group]",
    ))
      observer.observe(el);
    timer = setInterval(() => {
      if (!running) return;
      ticks.timer++;
      record("timer");
    }, 16);
    frame = requestAnimationFrame(raf);
    sample("armed");
  } catch (cause) {
    dispose();
    throw cause;
  }
  return true;
}
