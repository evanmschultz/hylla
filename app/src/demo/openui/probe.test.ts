// @vitest-environment jsdom

import { readFileSync } from "node:fs";
import path from "node:path";
import { expect, it, vi } from "vitest";

/**
 * The boot probe in `openui-demo.html` is the page's own failure surface and
 * the frame's report line. Its listeners stay on the window for good, so it
 * runs here in a file of its own.
 */

vi.setConfig({ testTimeout: 120_000 });

// jsdom's URL cannot read this module's own address, and vitest runs from `app/`.
const html = readFileSync(
  path.resolve(process.cwd(), "openui-demo.html"),
  "utf8",
);
const script = html.match(/<script>([\s\S]*?)<\/script>/)?.[1];
if (!script) throw new Error("openui-demo.html has lost its probe");
new Function(script)();

const lastAlert = () =>
  [...document.querySelectorAll('[role="alert"]')].pop()?.textContent ?? "";

it("still reports back to the page around it", () => {
  expect(script).toContain("demoProbe");
  expect(script).toContain("__demoUnknown");
});

it("an entry that throws on a bad value shows as an alert naming it", async () => {
  window.history.replaceState(null, "", "/openui-demo.html?device=tablet");
  const thrown = await import("./main").then(
    () => null,
    (e: Error) => e,
  );
  expect(thrown?.message).toMatch(/tablet/);

  // What a browser does with a module script that throws at the top level.
  window.dispatchEvent(
    new ErrorEvent("error", {
      message: thrown?.message,
      filename: "main.tsx",
      lineno: 1,
    }),
  );
  expect(lastAlert()).toMatch(/tablet/);
});

it("a stray rejection shows as an alert", () => {
  const event = Object.assign(new Event("unhandledrejection"), {
    reason: new Error("a stray rejection"),
  });
  window.dispatchEvent(event);
  expect(lastAlert()).toMatch(/a stray rejection/);
});
