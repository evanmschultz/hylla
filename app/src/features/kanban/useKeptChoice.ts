/**
 * One choice of the person's, remembered on this device in the app's
 * `settings` store: a settings.db row on the desktop, the app's own file on
 * the phone. A plain browser has neither, so there the choice lasts the page.
 *
 * Every failure is said: a choice that could not be read or saved, and a
 * saved one this build does not know.
 */

import { type AppStore, appStore } from "@/lib/appStore";
import { isTauriRuntime } from "@/lib/hylla";
import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";

/** What a kept choice is, and how it is named when a failure is said. */
export interface KeptChoice<T extends string> {
  /** The store key it is kept under. */
  readonly key: string;
  /** Shown before a saved choice is read, and when none is. */
  readonly fallback: T;
  readonly isChoice: (value: unknown) => value is T;
  /** Each choice's words, as the person sees it. */
  readonly label: Readonly<Record<T, string>>;
  /** The choice's name in a failure's title, starting small: "sort". */
  readonly what: string;
}

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

const capital = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

/**
 * How long a saved choice's read may take. A local store answers in far less;
 * past this the read is taken as failed, so a caller that waits for the choice
 * never waits for ever.
 */
export const KEPT_CHOICE_READ_MS = 5_000;

function defaultStore(): AppStore | null {
  return isTauriRuntime() ? appStore("settings") : null;
}

/**
 * @param store where the choice is kept; `null` keeps it for the page only.
 *   Defaults to the app's `settings` store wherever the app runs.
 */
export function useKeptChoice<T extends string>(
  choice: KeptChoice<T>,
  store?: AppStore | null,
): [T, (next: T) => void] {
  const [value, choose] = useKnownKeptChoice(choice, store);
  return [value, choose];
}

/**
 * As {@link useKeptChoice}, and whether the choice is known: true once the
 * saved one is read, its read failed or passed {@link KEPT_CHOICE_READ_MS},
 * once a choice is made, and at once where nothing is kept. An answer after
 * the deadline is ignored: the fallback was shown and said. A caller whose
 * work depends on the choice waits for it, so it does no work for the fallback
 * first.
 */
export function useKnownKeptChoice<T extends string>(
  choice: KeptChoice<T>,
  store?: AppStore | null,
): [T, (next: T) => void, boolean] {
  const [held] = useState(() => (store === undefined ? defaultStore() : store));
  const [value, setValue] = useState<T>(choice.fallback);
  const [known, setKnown] = useState(held === null);
  // A choice made before the saved one arrives is newer, so it stands.
  const chosen = useRef(false);
  const { key, fallback, isChoice, label, what } = choice;

  useEffect(() => {
    if (held === null) return;
    let live = true;
    const deadline = setTimeout(() => {
      if (!live) return;
      live = false;
      setKnown(true);
      if (chosen.current) return;
      toast.error(`${capital(what)} not loaded`, {
        description: `Showing ${label[fallback]}. The saved ${what} did not answer in ${KEPT_CHOICE_READ_MS / 1000} s.`,
      });
    }, KEPT_CHOICE_READ_MS);
    held.get<unknown>(key).then(
      (saved) => {
        if (!live) return;
        live = false;
        clearTimeout(deadline);
        setKnown(true);
        if (chosen.current || saved === undefined) return;
        if (isChoice(saved)) {
          setValue(saved);
          return;
        }
        toast.error(`Saved ${what} not known`, {
          description: `Showing ${label[fallback]}. Saved: ${JSON.stringify(saved)}`,
        });
      },
      (e: unknown) => {
        if (!live) return;
        live = false;
        clearTimeout(deadline);
        setKnown(true);
        toast.error(`${capital(what)} not loaded`, {
          description: `Showing ${label[fallback]}. ${message(e)}`,
        });
      },
    );
    return () => {
      live = false;
      clearTimeout(deadline);
    };
  }, [held, key, fallback, isChoice, label, what]);

  const choose = useCallback(
    (next: T) => {
      chosen.current = true;
      setValue(next);
      setKnown(true);
      if (held === null) return;
      held
        .set(key, next)
        .then(() => held.save())
        .catch((e: unknown) => {
          toast.error(`${capital(what)} not saved`, {
            description: message(e),
          });
        });
    },
    [held, key, what],
  );

  return [value, choose, known];
}
