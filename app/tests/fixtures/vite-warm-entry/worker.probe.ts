import { expect, test } from "@playwright/test";

// biome-ignore lint/correctness/noEmptyPattern: worker entry needs no browser fixture.
test("a worker enters only after the real entry has warmed", async ({}) => {
  const origin = process.env.HYLLA_WARM_PROBE_ORIGIN;
  if (!origin) throw new Error("probe origin is required");
  // Global setup owns the real render; this records when a worker can start.
  const entered = await fetch(`${origin}/__warm_probe_worker`, {
    method: "POST",
  });
  expect(entered.ok).toBe(true);
});
