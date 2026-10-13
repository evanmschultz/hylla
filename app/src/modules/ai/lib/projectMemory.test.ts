// @vitest-environment jsdom
import { mockIPC } from "@tauri-apps/api/mocks";
import { beforeEach, describe, expect, it } from "vitest";
import { PROJECT_MEMORY_FILE, readProjectMemory } from "./projectMemory";

const files = new Map<string, string>();
const reads: string[] = [];

// The desktop's file reads, at Tauri's IPC: the real `native` client and the
// real memory reader send them.
beforeEach(() => {
  files.clear();
  reads.length = 0;
  mockIPC((cmd, raw) => {
    if (cmd !== "fs_read_file") throw `the test's desktop has no ${cmd}`;
    const path = (raw as { path: string }).path;
    reads.push(path);
    const content = files.get(path);
    if (content === undefined) throw `ENOENT ${path}`;
    return { kind: "text", content, size: content.length };
  });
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
