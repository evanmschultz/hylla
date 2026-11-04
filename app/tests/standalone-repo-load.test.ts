import { readdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { describe, expect, it } from "vitest";
import { makeStandaloneRepo } from "./e2e/standalone-repo";

/**
 * A standalone tree made as a spec file loads is never removed: Playwright
 * loads the file in processes that never run its `afterAll`. So outside a
 * test or hook it refuses, before it makes anything.
 */
describe("makeStandaloneRepo outside a Playwright test", () => {
  it("refuses, and makes no tree", () => {
    const tag = `load-guard-${process.pid}`;
    const made = () =>
      readdirSync(tmpdir()).filter((n) => n.startsWith(`hylla-e2e-${tag}-`));
    expect(() => makeStandaloneRepo(tag)).toThrow(
      /in a test or a beforeAll hook, never as the spec file loads/,
    );
    expect(made()).toEqual([]);
  });
});
