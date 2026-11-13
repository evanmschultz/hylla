// @vitest-environment jsdom

import { LoadFailedBoundary } from "@/components/LoadFailedBoundary";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import * as React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  LOAD_RETRY_PAUSES_MS,
  lazyWithRetry,
  type RetryingLazy,
} from "./lazyWithRetry";

function Board({ name }: { name: string }) {
  return <p>board for {name}</p>;
}

/** A load that fails `failures` times, then gives the board. */
function flakyLoad(failures: number) {
  const state = { calls: 0, failures };
  const load = vi.fn(() => {
    state.calls += 1;
    return state.calls <= state.failures
      ? Promise.reject(new TypeError("Importing a module script failed."))
      : Promise.resolve({ default: Board });
  });
  return { load, state };
}

const unhandled: unknown[] = [];
const onUnhandled = (reason: unknown) => unhandled.push(reason);

let warn: ReturnType<typeof vi.spyOn>;
let error: ReturnType<typeof vi.spyOn>;

beforeEach(() => {
  unhandled.length = 0;
  process.on("unhandledRejection", onUnhandled);
  warn = vi.spyOn(console, "warn").mockImplementation(() => {});
  error = vi.spyOn(console, "error").mockImplementation(() => {});
});

afterEach(() => {
  cleanup();
  process.off("unhandledRejection", onUnhandled);
  vi.restoreAllMocks();
});

function mount(lazyPage: RetryingLazy<{ name: string }>, reload = vi.fn()) {
  render(
    <LoadFailedBoundary
      title="Board"
      className=""
      onRetry={lazyPage.retry}
      reload={reload}
    >
      <React.Suspense fallback={<p role="status">loading</p>}>
        <lazyPage.Page name="hylla" />
      </React.Suspense>
    </LoadFailedBoundary>,
  );
  return reload;
}

function pressTryAgain() {
  act(() => {
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
  });
}

/** No pause, so a test waits on promises, not clocks. */
const NO_PAUSE = { pauses: [0, 0], what: "the board" };

describe("lazyWithRetry", () => {
  it("waits a short, growing pause between a small fixed number of tries", () => {
    expect(LOAD_RETRY_PAUSES_MS).toEqual([300, 1000]);
  });

  it("shows the page and no alert when a load fails once, then works", async () => {
    const { load } = flakyLoad(1);
    mount(lazyWithRetry(load, NO_PAUSE));
    expect(await screen.findByText("board for hylla")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(load).toHaveBeenCalledTimes(2);
    // The passing failure is a warning, never an error a console check counts.
    expect(warn).toHaveBeenCalledTimes(1);
    expect(error).not.toHaveBeenCalled();
    expect(unhandled).toEqual([]);
  });

  it("shows the alert with Try again once every try fails, and stops trying", async () => {
    const { load } = flakyLoad(Number.POSITIVE_INFINITY);
    mount(lazyWithRetry(load, NO_PAUSE));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Board failed to load");
    expect(alert.textContent).toContain("Importing a module script failed.");
    const button = screen.getByRole("button", { name: "Try again" });
    // Focus was nowhere once the page went, so it lands on the way forward.
    expect(document.activeElement).toBe(button);
    expect(load).toHaveBeenCalledTimes(NO_PAUSE.pauses.length + 1);
    await act(() => new Promise((r) => setTimeout(r, 20)));
    expect(load).toHaveBeenCalledTimes(NO_PAUSE.pauses.length + 1);
    expect(unhandled).toEqual([]);
  });

  it("loads the page anew when Try again is pressed after the cause is gone", async () => {
    const { load, state } = flakyLoad(Number.POSITIVE_INFINITY);
    const reload = mount(lazyWithRetry(load, NO_PAUSE));
    await screen.findByRole("alert");
    state.failures = 0;
    pressTryAgain();
    expect(await screen.findByText("board for hylla")).toBeTruthy();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(reload).not.toHaveBeenCalled();
    expect(unhandled).toEqual([]);
  });

  it("reloads the window when a Try again in place has failed too", async () => {
    const { load } = flakyLoad(Number.POSITIVE_INFINITY);
    const reload = mount(lazyWithRetry(load, NO_PAUSE));
    await screen.findByRole("alert");
    pressTryAgain();
    await screen.findByRole("alert");
    expect(load).toHaveBeenCalledTimes(2 * (NO_PAUSE.pauses.length + 1));
    expect(reload).not.toHaveBeenCalled();
    pressTryAgain();
    expect(reload).toHaveBeenCalledTimes(1);
  });

  it("keeps focus where the person put it outside the failed page", async () => {
    const { load } = flakyLoad(Number.POSITIVE_INFINITY);
    const outside = document.createElement("input");
    document.body.append(outside);
    outside.focus();
    mount(lazyWithRetry(load, NO_PAUSE));
    await screen.findByRole("alert");
    expect(document.activeElement).toBe(outside);
    outside.remove();
  });

  it("never swaps out a page that loaded", async () => {
    const { load } = flakyLoad(0);
    const lazyPage = lazyWithRetry(load, NO_PAUSE);
    mount(lazyPage);
    await screen.findByText("board for hylla");
    lazyPage.retry();
    cleanup();
    mount(lazyPage);
    await screen.findByText("board for hylla");
    expect(load).toHaveBeenCalledTimes(1);
  });
});
