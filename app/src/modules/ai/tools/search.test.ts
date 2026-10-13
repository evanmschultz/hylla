// @vitest-environment jsdom
import type { ToolExecutionOptions } from "ai";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ToolContext } from "./context";

/** What the desktop's search commands answer next. */
const desk = vi.hoisted(() => ({
  grep: null as unknown,
  glob: null as unknown,
}));

// The desktop's file commands at Tauri's IPC, answering before any module
// loads: the real `native` client and the real tools send them. The desktop
// resolves every path as given.
await vi.hoisted(async () => {
  const { mockIPC } = await import("@tauri-apps/api/mocks");
  mockIPC((cmd, raw) => {
    const args = (raw ?? {}) as Record<string, unknown>;
    if (cmd.startsWith("plugin:event|")) return null;
    switch (cmd) {
      case "fs_canonicalize":
        return args.path;
      case "fs_grep":
        return desk.grep;
      case "fs_glob":
        return desk.glob;
      default:
        throw `the test's desktop has no ${cmd}`;
    }
  });
});

import { buildSearchTools } from "./search";

const toolOptions: ToolExecutionOptions = {
  toolCallId: "tool-call",
  messages: [],
};

function makeContext(): ToolContext {
  return {
    getCwd: () => "/workspace",
    getWorkspaceRoot: () => "/workspace",
    getTerminalContext: () => null,
    isActiveTerminalPrivate: () => false,
    injectIntoActivePty: () => false,
    openPreview: () => false,
    spawnAgent: () => null,
    readAgentOutput: () => null,
    readCache: new Map(),
    getSessionId: () => "session",
  };
}

type GrepToolResult = {
  hits: { path: string; rel: string; line: number; text: string }[];
};

type GlobToolResult = {
  hits: { path: string; rel: string }[];
};

describe("AI search tools path safety", () => {
  beforeEach(() => {
    desk.grep = null;
    desk.glob = null;
  });

  it("filters grep hits that read_file would refuse", async () => {
    desk.grep = {
      hits: [
        {
          path: "/workspace/src/app.ts",
          rel: "workspace/src/app.ts",
          line: 7,
          text: "const tokenName = 'safe fixture';",
        },
        {
          path: "/workspace/secrets.json",
          rel: "workspace/secrets.json",
          line: 1,
          text: '{"token":"secret"}',
        },
        {
          path: "/workspace/server.pem",
          rel: "workspace/server.pem",
          line: 1,
          text: "BEGIN PRIVATE KEY",
        },
        {
          path: "/etc/passwd",
          rel: "etc/passwd",
          line: 1,
          text: "root:x:0:0:root:/root:/bin/sh",
        },
      ],
      truncated: false,
      files_scanned: 4,
      skipped_protected: [],
    };

    const tools = buildSearchTools(makeContext());
    const execute = tools.grep.execute;
    if (!execute) throw new Error("grep tool execute missing");
    const result = (await execute(
      { pattern: "token|root|PRIVATE KEY", root: "/" },
      toolOptions,
    )) as GrepToolResult;

    expect(result.hits.map((h) => h.path)).toEqual(["/workspace/src/app.ts"]);
    expect(result.hits.map((h) => h.text)).toEqual([
      "const tokenName = 'safe fixture';",
    ]);
  });

  it("filters glob hits that enumerate sensitive paths", async () => {
    desk.glob = {
      hits: [
        { path: "/home/me/project/src/index.ts", rel: "src/index.ts" },
        { path: "/home/me/project/id_rsa", rel: "id_rsa" },
        { path: "/home/me/project/.ssh/config", rel: ".ssh/config" },
        { path: "service-account-prod.json", rel: "service-account-prod.json" },
        { path: "/etc/passwd", rel: "../../etc/passwd" },
      ],
      truncated: false,
      skipped_protected: [],
    };

    const tools = buildSearchTools(makeContext());
    const execute = tools.glob.execute;
    if (!execute) throw new Error("glob tool execute missing");
    const result = (await execute(
      { pattern: "**/*", root: "/home/me/project" },
      toolOptions,
    )) as GlobToolResult;

    expect(result.hits).toEqual([
      { path: "/home/me/project/src/index.ts", rel: "src/index.ts" },
    ]);
  });
});
