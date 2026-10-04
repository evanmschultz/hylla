import { describe, expect, it } from "vitest";
import { drillFolder } from "./drill";

describe("the folder the phone's list shows", () => {
  it("is the root when nothing is open", () => {
    expect(drillFolder("/proj", new Set())).toBe("/proj");
  });

  it("is the last folder of the open chain, whatever order it was opened in", () => {
    expect(drillFolder("/proj", new Set(["/proj/src/app", "/proj/src"]))).toBe(
      "/proj/src/app",
    );
  });

  it("stops where the chain breaks", () => {
    // `/proj/src` was closed; a folder still open beneath it is not reachable.
    expect(drillFolder("/proj", new Set(["/proj/src/app/views"]))).toBe(
      "/proj",
    );
  });

  it("never takes a name that only starts the same for a child", () => {
    expect(drillFolder("/proj", new Set(["/project/src"]))).toBe("/proj");
    expect(drillFolder("/proj", new Set(["/proj"]))).toBe("/proj");
  });

  it("walks down from the filesystem root", () => {
    expect(drillFolder("/", new Set(["/Users", "/Users/me"]))).toBe(
      "/Users/me",
    );
  });
});
