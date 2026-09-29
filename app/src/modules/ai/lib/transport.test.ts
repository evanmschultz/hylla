import type { UIMessage } from "@ai-sdk/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const files = vi.hoisted(() => new Map<string, string>());
const reads = vi.hoisted(() => [] as string[]);
const runs = vi.hoisted(() => [] as { projectMemory: unknown }[]);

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
vi.mock("./agent", () => ({
  runAgentStream: async (opts: { projectMemory: unknown }) => {
    runs.push(opts);
    return { toUIMessageStream: () => "stream" };
  },
}));

import type { ToolContext } from "../tools/tools";
import { EMPTY_PROVIDER_KEYS } from "./keyring";
import { createContextAwareTransport } from "./transport";

function transportAt(workspaceRoot: string) {
  return createContextAwareTransport({
    getKeys: () => EMPTY_PROVIDER_KEYS,
    toolContext: {} as ToolContext,
    getModelId: () => "m",
    getCustomInstructions: () => "",
    getAgentPersona: () => null,
    getLive: () => ({
      cwd: null,
      terminalPrivate: false,
      workspaceRoot,
      activeFile: null,
    }),
  });
}

const messages: UIMessage[] = [
  { id: "1", role: "user", parts: [{ type: "text", text: "hi" }] },
];

beforeEach(() => {
  files.clear();
  reads.length = 0;
  runs.length = 0;
});

describe("context-aware transport project memory", () => {
  it("sends HYLLA.md from the workspace root as project memory", async () => {
    files.set("/proj-a/HYLLA.md", "hylla rules");
    files.set("/proj-a/AGENTS.md", "other rules");
    await transportAt("/proj-a").sendMessages({ messages });
    expect(reads).toEqual(["/proj-a/HYLLA.md"]);
    expect(runs[0]?.projectMemory).toBe("hylla rules");
  });

  it("sends no project memory when only another memory file exists", async () => {
    files.set("/proj-b/AGENTS.md", "other rules");
    await transportAt("/proj-b").sendMessages({ messages });
    expect(runs[0]?.projectMemory).toBeNull();
  });
});
