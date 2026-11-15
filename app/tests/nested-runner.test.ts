// @vitest-environment node
import { expect, it } from "vitest";
import { nestedEnv } from "./nested-runner";

it("never gives a nested server its outer runner's report or failure path", () => {
  const outer = {
    XTASK_E2E_PAGE_SERVER_FAILURE: "/outer/failure.json",
    PLAYWRIGHT_JSON_OUTPUT_FILE: "/outer/report.json",
    PATH: "/kept/path",
  };
  expect(nestedEnv(outer)).toEqual({ PATH: "/kept/path" });
  expect(outer.XTASK_E2E_PAGE_SERVER_FAILURE).toBe("/outer/failure.json");
});
