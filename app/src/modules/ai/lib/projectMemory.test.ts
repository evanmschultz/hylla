import { beforeEach, describe, expect, it, vi } from "vitest";

const files = vi.hoisted(() => new Map<string, string>());
const reads = vi.hoisted(() => [] as string[]);

vi.mock("./native", () => ({
  native: {
    readFile: async (path: string) => {
      reads.push(path);
      const content = files.get(path);
      if (content === undefined) throw new Error(`ENOENT ${path}`);
      return { kind: "text", content };
    },
  },
}));

import { PROJECT_MEMORY_FILE, readProjectMemory } from "./projectMemory";

beforeEach(() => {
  files.clear();
  reads.length = 0;
});

describe("readProjectMemory", () => {
  it("names HYLLA.md as the project memory file", () => {
    expect(PROJECT_MEMORY_FILE).toBe("HYLLA.md");
  });

  it("reads <root>/HYLLA.md", async () => {
    files.set("/w1/HYLLA.md", "hylla memory");
    expect(await readProjectMemory("/w1/")).toBe("hylla memory");
    expect(reads).toEqual(["/w1/HYLLA.md"]);
  });

  it("reads no other memory file: AGENTS.md with no HYLLA.md is null", async () => {
    files.set("/w2/AGENTS.md", "other memory");
    expect(await readProjectMemory("/w2")).toBeNull();
    expect(reads).toEqual(["/w2/HYLLA.md"]);
  });

  it("is null with no workspace root", async () => {
    expect(await readProjectMemory(null)).toBeNull();
    expect(reads).toEqual([]);
  });
});
