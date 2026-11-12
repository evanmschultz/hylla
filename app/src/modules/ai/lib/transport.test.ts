// @vitest-environment jsdom
import type { UIMessage } from "@ai-sdk/react";
import { beforeEach, describe, expect, it, vi } from "vitest";

const ipcCalls = vi.hoisted(() => [] as string[]);
const prompts = vi.hoisted(
  () => [] as { system: unknown; messages: unknown }[],
);

// The desktop at Tauri's IPC, answering before any module loads: some
// subscribe to the desktop's events as they load. Any other call is recorded,
// so a send that reaches into the workspace shows up here.
await vi.hoisted(async () => {
  const { mockIPC } = await import("@tauri-apps/api/mocks");
  mockIPC((cmd) => {
    if (cmd.startsWith("plugin:event|")) return null;
    ipcCalls.push(cmd);
    throw `the test's desktop has no ${cmd}`;
  });
});

// The model call is the boundary: the AI SDK's `streamText` would reach the
// network, so it is caught here with what the agent asked of it. The
// transport and the agent run for real.
vi.mock("ai", async (importOriginal) => ({
  ...(await importOriginal<typeof import("ai")>()),
  streamText: (opts: { system: unknown; messages: unknown }) => {
    prompts.push(opts);
    return { toUIMessageStream: () => "stream" };
  },
}));

import type { ToolContext } from "../tools/tools";
import { selectSystemPrompt } from "../config";
import { EMPTY_PROVIDER_KEYS } from "./keyring";
import { createContextAwareTransport } from "./transport";

const MODEL_ID = "ollama-local";

function transportAt(workspaceRoot: string) {
  return createContextAwareTransport({
    getKeys: () => EMPTY_PROVIDER_KEYS,
    toolContext: {} as ToolContext,
    // A local model: no key, and nothing is sent until the SDK is asked.
    getModelId: () => MODEL_ID,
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

beforeEach(() => {
  ipcCalls.length = 0;
  prompts.length = 0;
});

describe("context-aware transport payload", () => {
  it("sends the model's system prompt alone and reads no workspace file", async () => {
    await transportAt("/proj-a").sendMessages({ messages });
    expect(ipcCalls).toEqual([]);
    expect(prompts).toHaveLength(1);
    expect(prompts[0].system).toEqual([
      { role: "system", content: selectSystemPrompt(MODEL_ID) },
    ]);
  });

  it("puts the workspace root in the last user message's env block", async () => {
    await transportAt("/proj-a").sendMessages({ messages });
    expect(prompts[0].messages).toEqual([
      {
        role: "user",
        content: [
          {
            type: "text",
            text: "<env>\nworkspace_root: /proj-a\n</env>\n\nhi",
          },
        ],
      },
    ]);
  });
});
