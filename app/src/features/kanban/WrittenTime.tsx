import { usePreferencesStore } from "@/modules/settings/preferences";
import { useSyncExternalStore } from "react";
import { writtenTime } from "./formatWrittenTime";

const listeners = new Set<() => void>();
let now = new Date();
let timer: ReturnType<typeof setInterval> | undefined;

function subscribe(listener: () => void) {
  listeners.add(listener);
  if (listeners.size === 1) {
    now = new Date();
    // A board can show many times; one clock keeps them on the same calendar day.
    timer = setInterval(() => {
      now = new Date();
      for (const notify of listeners) notify();
    }, 60_000);
  }
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0) {
      clearInterval(timer);
      timer = undefined;
    }
  };
}

function snapshot() {
  return now;
}

/** A time in the words `WrittenTime` draws it in, on the same clock. */
export function useWrittenTime(): (at: string) => string {
  const clock = usePreferencesStore((s) => s.clockFormat);
  const now = useSyncExternalStore(subscribe, snapshot);
  return (at) => writtenTime(at, clock, now);
}

export function WrittenTime({ at }: { at?: string | null }) {
  const clock = usePreferencesStore((s) => s.clockFormat);
  const now = useSyncExternalStore(subscribe, snapshot);
  if (at == null)
    return (
      <span className="text-small text-muted-foreground">Time not kept</span>
    );
  const date = new Date(at);
  const full = Number.isNaN(date.getTime())
    ? at
    : date.toLocaleString(undefined, {
        dateStyle: "full",
        timeStyle: "long",
        hour12: clock === "12",
      });
  return (
    <time
      dateTime={at}
      title={full}
      className="text-small text-muted-foreground"
    >
      <span aria-hidden="true">{writtenTime(at, clock, now)}</span>
      <span className="sr-only">{full}</span>
    </time>
  );
}
