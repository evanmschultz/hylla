import { expect, test } from "@playwright/test";

test("the owned page server exits", async ({ request }) => {
  if (process.env.PAGE_SERVER_CONTROL === "healthy") {
    const response = await request.get(
      `http://127.0.0.1:${process.env.PAGE_SERVER_PORT}/`,
    );
    expect(response.ok()).toBe(true);
    return;
  }
  await request.get(`http://127.0.0.1:${process.env.PAGE_SERVER_PORT}/exit`);
  // Keep the worker occupied until the runner sees the failure file and interrupts itself.
  await new Promise(() => {});
});

test("a later spec must not start after server death", async () => {
  if (process.env.PAGE_SERVER_CONTROL === "healthy") return;
  throw new Error("LATER_SPEC_STARTED_AFTER_PAGE_SERVER_EXIT");
});
