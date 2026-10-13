// @vitest-environment jsdom
import type { UIMessage } from "@ai-sdk/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const files = vi.hoisted(() => new Map<string, string>());
const reads = vi.hoisted(() => [] as string[]);
const prompts = vi.hoisted(() => [] as { system: unknown }[]);

// The desktop's file reads, at Tauri's IPC, answering before any module
// loads: some subscribe to the desktop's events as they load.
await vi.hoisted(async () => {
  const { mockIPC } = await import("@tauri-apps/api/mocks");
  mockIPC((cmd, raw) => {
    if (cmd.startsWith("plugin:event|")) return null;
    if (cmd !== "fs_read_file") throw `the test's desktop has no ${cmd}`;
    const path = (raw as { path: string }).path;
    reads.push(path);
    const content = files.get(path);
    if (content === undefined) throw `ENOENT ${path}`;
    return { kind: "text", content, size: content.length };
  });
});

// The model call is the boundary: the AI SDK's `streamText` would reach the
// network, so it is caught here with what the agent asked of it. The
// transport, the agent and the memory reader run for real.
vi.mock("ai", async (importOriginal) => ({
  ...(await importOriginal<typeof import("ai")>()),
  streamText: (opts: { system: unknown }) => {
    prompts.push(opts);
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
    // A local model: no key, and nothing is sent until the SDK is asked.
    getModelId: () => "ollama-local",
    getOllamaBaseURL: () => "http://127.0.0.1:11434",
    getOllamaModelId: () => "llama3",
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

/** Everything the agent put in the system prompt, as one text. */
const systemSent = () => JSON.stringify(prompts[0]?.system ?? null);

beforeEach(() => {
  files.clear();
  reads.length = 0;
  prompts.length = 0;
});

describe("context-aware transport project memory", () => {
  it("sends HYLLA.md from the workspace root as project memory", async () => {
    files.set("/proj-a/HYLLA.md", "hylla rules");
    files.set("/proj-a/AGENTS.md", "other rules");
    await transportAt("/proj-a").sendMessages({ messages });
    expect(reads).toEqual(["/proj-a/HYLLA.md"]);
    expect(systemSent()).toContain("hylla rules");
    expect(systemSent()).not.toContain("other rules");
  });

  it("sends no project memory when only another memory file exists", async () => {
    files.set("/proj-b/AGENTS.md", "other rules");
    await transportAt("/proj-b").sendMessages({ messages });
    expect(prompts).toHaveLength(1);
    expect(systemSent()).not.toContain("other rules");
    expect(systemSent()).not.toContain("HYLLA.md");
  });
});
