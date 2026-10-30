// @vitest-environment jsdom

import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { lazy, Suspense } from "react";
import { afterEach, expect, it, vi } from "vitest";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

it("an expired panel wait preserves its last assertion rather than naming the timeout", async () => {
  vi.useFakeTimers();
  const Section = lazy(
    () => new Promise<{ default: () => React.JSX.Element }>(() => {}),
  );
  render(
    <Suspense fallback={<div role="status">Loading prompts…</div>}>
      <Section />
    </Suspense>,
  );
  const failure = vi
    .waitFor(() => {
      expect(screen.getByRole("status").textContent).toBe("");
    })
    .then(
      () => {
        throw new Error("the held section must not load");
      },
      (error: unknown) => error,
    );
  await vi.advanceTimersByTimeAsync(1000);
  const error = await failure;
  expect(error).toBeInstanceOf(Error);
  expect((error as Error).name).toBe("AssertionError");
  expect((error as Error).message).toContain("Loading prompts");
});

it("a Testing Library deadline preserves a wrong-length assertion and its timeout provenance", async () => {
  let expired = false;
  const error = await waitFor(
    () => {
      expect(["kept notice"]).toHaveLength(2);
    },
    {
      timeout: 20,
      onTimeout: (failure) => {
        expired = true;
        return failure;
      },
    },
  ).then(
    () => {
      throw new Error("the unchanged list must not gain a notice");
    },
    (failure: unknown) => failure,
  );
  expect(expired).toBe(true);
  expect(error).toBeInstanceOf(Error);
  expect((error as Error).name).toBe("AssertionError");
  expect((error as Error).message).toContain("length of 2");
});

it("a settings panel wait commits a lazy section after its module resolves", async () => {
  let release!: (value: { default: () => React.JSX.Element }) => void;
  const module = new Promise<{ default: () => React.JSX.Element }>(
    (resolve) => {
      release = resolve;
    },
  );
  const Section = lazy(() => module);
  render(
    <Suspense fallback={<div role="status">Loading prompts…</div>}>
      <Section />
    </Suspense>,
  );
  expect(screen.getByRole("status").textContent).toBe("Loading prompts…");
  release({ default: () => <h2>Prompt templates</h2> });
  await vi.waitFor(() => {
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.getByRole("heading").textContent).toBe("Prompt templates");
  });
});
