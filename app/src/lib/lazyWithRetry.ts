import * as React from "react";

/**
 * Pauses before each further try of a page that did not load. A busy dev
 * server or a webview hiccup fails one fetch; a short wait then works.
 */
export const LOAD_RETRY_PAUSES_MS: readonly number[] = [300, 1000];

export type RetryingLazy<P> = {
  /** Stable component: it renders whichever load is current. */
  Page: React.ComponentType<P>;
  /** Starts a fresh load on the next render, if the last one failed. */
  retry: () => void;
};

type Options = {
  /** Named in the warning, for example "the board". */
  what: string;
  pauses?: readonly number[];
};

/**
 * Calls `load` afresh until it works or the pauses run out; only then does
 * the error go on. A passing failure is a warning: the page still loaded.
 */
export async function loadWithRetry<T>(
  load: () => Promise<T>,
  { what, pauses = LOAD_RETRY_PAUSES_MS }: Options,
): Promise<T> {
  for (let tried = 0; ; tried++) {
    try {
      return await load();
    } catch (error) {
      const pause = pauses[tried];
      if (pause === undefined) throw error;
      console.warn(
        `hylla: ${what} did not load; trying again in ${pause} ms:`,
        error,
      );
      await new Promise((done) => setTimeout(done, pause));
    }
  }
}

/**
 * `React.lazy` keeps a failed load forever, so a page that failed once stays
 * failed until the window reloads. This one tries again on its own, and
 * `retry` gives the next render a fresh load. A load that worked is kept:
 * swapping it would remount every page already showing.
 */
// biome-ignore lint/suspicious/noExplicitAny: the bound `React.lazy` itself takes.
export function lazyWithRetry<T extends React.ComponentType<any>>(
  load: () => Promise<{ default: T }>,
  options: Options,
): RetryingLazy<React.ComponentProps<T>> {
  let failed = false;
  const fresh = () =>
    React.lazy(() =>
      loadWithRetry(load, options).catch((error: unknown) => {
        failed = true;
        throw error;
      }),
    );
  let current = fresh();
  function Page(props: React.ComponentProps<T>) {
    return React.createElement(current, props);
  }
  return {
    Page,
    retry: () => {
      if (!failed) return;
      failed = false;
      current = fresh();
    },
  };
}
