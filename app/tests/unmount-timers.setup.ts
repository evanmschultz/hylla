import { afterAll, vi } from "vitest";

// An unmounted Radix FocusScope returns focus from a 0 ms timer. Run past the
// file's end, it meets Node's CustomEvent once jsdom is gone and fails the run,
// so each file's 0 ms timers run before its environment closes.
afterAll(async () => {
  vi.useRealTimers();
  await new Promise((resolve) => setTimeout(resolve, 0));
});
