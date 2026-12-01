// @vitest-environment jsdom
import { diagnosticsReporter } from "@/modules/editor/lib/diagnosticsReporter";
import { useDiagnosticsStore } from "@/modules/editor/lib/diagnosticsStore";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { useWorkspaceEnvStore } from "@/modules/workspace";
import { EditorState, StateEffect } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { acquireDocExtension, type LspDocHandle } from "./sessionManager";
import { pathToFileUri } from "./uri";

// The language-server session runs for real: the session manager, Hylla's
// client and its Tauri transport. Only the desktop answers, through Tauri's
// own IPC mock, and behind `lsp_send` one language server answers as
// TypeScript 7 (`tsc --lsp --stdio`) does: it offers `diagnosticProvider` and
// never pushes a file's diagnostics, so the editor must ask for them. Its
// answers below are the shapes a probe of `tsc` 7.0.2 returned. Installed
// once: a session's message channel is a callback the mock holds.
const server = await vi.hoisted(async () => {
  const state = {
    /** Every message the app sent the language server, parsed. */
    sent: [] as { id?: number; method?: string; params?: unknown }[],
    channel: 0,
    replies: 0,
    /** What `initialize` offers. */
    capabilities: {} as Record<string, unknown>,
    /** Each pull's answer, by document uri. */
    report: (_uri: string): unknown => ({ kind: "full", items: [] }),
    deliver: (_msg: unknown) => {},
  };
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  const internals = () =>
    (
      window as unknown as {
        __TAURI_INTERNALS__: {
          runCallback: (id: number, data: unknown) => void;
        };
      }
    ).__TAURI_INTERNALS__;
  state.deliver = (msg) => {
    const bytes = new TextEncoder().encode(JSON.stringify(msg)).buffer;
    queueMicrotask(() =>
      internals().runCallback(state.channel, {
        index: state.replies++,
        message: bytes,
      }),
    );
  };
  mocks.mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      switch (cmd) {
        case "lsp_detect":
          return "/opt/homebrew/bin/tsc";
        case "lsp_resolve_root":
          return "/proj";
        case "lsp_host_pid":
          return 1;
        case "lsp_spawn":
          state.channel = (args.onMessage as { id: number }).id;
          return 7;
        case "lsp_send": {
          const msg = JSON.parse(String(args.message));
          state.sent.push(msg);
          if (msg.method === "initialize") {
            state.deliver({
              jsonrpc: "2.0",
              id: msg.id,
              result: { capabilities: state.capabilities },
            });
          } else if (msg.method === "textDocument/diagnostic") {
            state.deliver({
              jsonrpc: "2.0",
              id: msg.id,
              result: state.report(msg.params.textDocument.uri),
            });
          }
          return null;
        }
        case "lsp_kill":
          return null;
        default:
          throw new Error(`unanswered IPC command: ${cmd}`);
      }
    },
    { shouldMockEvents: true },
  );
  return state;
});

/** `tsc` 7's own capability, as `initialize` answered the probe. */
const PULLS = {
  diagnosticProvider: {
    identifier: "typescript",
    interFileDependencies: true,
    workspaceDiagnostics: false,
  },
};

/** Two type errors and a warning, in the shape `tsc` 7 answered the probe. */
function full(lines = 3) {
  const at = (line: number) => ({
    start: { line, character: 6 },
    end: { line, character: 11 },
  });
  return {
    kind: "full",
    items: [
      {
        range: at(0),
        message: "Type 'string' is not assignable to type 'number'.",
        severity: 1,
        code: 2322,
        source: "ts",
      },
      {
        range: at(1),
        message: "Type 'number' is not assignable to type 'string'.",
        severity: 1,
        code: 2322,
        source: "ts",
      },
      {
        range: at(Math.min(2, lines - 1)),
        message: "'unused' is declared but its value is never read.",
        severity: 2,
        code: 6133,
        source: "ts",
      },
    ],
  };
}

// The session manager loads the client and its transport on first use. Loaded
// here, while the file loads, so the first test's time is the session's work,
// not the transform of the client's module graph, which waits behind every
// other worker's transforms when the machine is busy.
await Promise.all([import("./client"), import("./transport")]);

const TEXT =
  'const count: number = "three";\nconst names: string = 42;\nconst unused = 1;\n';

const views: EditorView[] = [];
const handles: LspDocHandle[] = [];

beforeAll(() => {
  usePreferencesStore.setState({ lspActivation: { typescript: "enabled" } });
  useWorkspaceEnvStore.getState().setEnv({ kind: "local" });
});

afterEach(() => {
  for (const v of views.splice(0)) v.destroy();
  for (const h of handles.splice(0)) h.release();
  server.sent.length = 0;
  server.report = () => full();
});

/** One file open in an editor, with the real session's extension and the
 * reporter the status bar's counter reads. */
async function open(path: string): Promise<EditorView> {
  const handle = await acquireDocExtension(path, "ts");
  if (!handle) throw new Error(`no language-server session for ${path}`);
  handles.push(handle);
  const view = new EditorView({
    state: EditorState.create({
      doc: TEXT,
      extensions: [handle.extension, diagnosticsReporter(() => path)],
    }),
    parent: document.body,
  });
  views.push(view);
  return view;
}

function counts(path: string) {
  return useDiagnosticsStore.getState().byPath[path];
}

function pulls(path: string): number {
  const uri = pathToFileUri(path);
  return server.sent.filter(
    (m) =>
      m.method === "textDocument/diagnostic" &&
      (m.params as { textDocument: { uri: string } }).textDocument.uri === uri,
  ).length;
}

describe("diagnostics from a server that answers only when asked", () => {
  // The first session's `initialize` fixes what the server offers for the
  // whole file: every test here runs against one TypeScript 7 session.
  server.capabilities = PULLS;
  server.report = () => full();

  it("asks once the file is open, and the counter reads what the server found", async () => {
    await open("/proj/bad.ts");

    await vi.waitFor(() => expect(counts("/proj/bad.ts")).toBeDefined(), {
      timeout: 3000,
    });
    await vi.waitFor(
      () => expect(counts("/proj/bad.ts")).toEqual({ errors: 2, warnings: 1 }),
      { timeout: 3000 },
    );
    const opened = server.sent.findIndex(
      (m) => m.method === "textDocument/didOpen",
    );
    const asked = server.sent.findIndex(
      (m) => m.method === "textDocument/diagnostic",
    );
    expect({
      declared: (
        server.sent.find((m) => m.method === "initialize")?.params as {
          capabilities: { textDocument: { diagnostic?: unknown } };
        }
      ).capabilities.textDocument.diagnostic,
      askedAfterOpen: opened !== -1 && asked > opened,
    }).toEqual({
      declared: { dynamicRegistration: false, relatedDocumentSupport: false },
      askedAfterOpen: true,
    });
  });

  it("asks again once an edit settles, and an emptied file clears the counter", async () => {
    const view = await open("/proj/fixed.ts");
    await vi.waitFor(
      () =>
        expect(counts("/proj/fixed.ts")).toEqual({ errors: 2, warnings: 1 }),
      { timeout: 3000 },
    );
    const before = pulls("/proj/fixed.ts");

    // An edit that leaves every range in place: only a fresh answer can
    // clear the counter, never the editor mapping the old ones away.
    server.report = () => ({ kind: "full", items: [] });
    view.dispatch({ changes: { from: view.state.doc.length, insert: "\n" } });
    const mapped = counts("/proj/fixed.ts");

    await vi.waitFor(() => expect(pulls("/proj/fixed.ts")).toBe(before + 1), {
      timeout: 3000,
    });
    await vi.waitFor(
      () =>
        expect(counts("/proj/fixed.ts")).toEqual({ errors: 0, warnings: 0 }),
      { timeout: 3000 },
    );
    expect(mapped).toEqual({ errors: 2, warnings: 1 });
  });

  it("asks again when the server says its answers changed", async () => {
    await open("/proj/other.ts");
    await vi.waitFor(() => expect(pulls("/proj/other.ts")).toBe(1), {
      timeout: 3000,
    });

    server.deliver({
      jsonrpc: "2.0",
      id: 900,
      method: "workspace/diagnostic/refresh",
    });

    await vi.waitFor(() => expect(pulls("/proj/other.ts")).toBe(2), {
      timeout: 3000,
    });
    const reply = server.sent.find((m) => m.id === 900);
    expect(reply).toEqual({ jsonrpc: "2.0", id: 900, result: null });
  });

  it("keeps what it has when the server says nothing changed", async () => {
    await open("/proj/same.ts");
    await vi.waitFor(
      () => expect(counts("/proj/same.ts")).toEqual({ errors: 2, warnings: 1 }),
      { timeout: 3000 },
    );
    server.report = () => ({ kind: "unchanged", resultId: "r1" });

    server.deliver({
      jsonrpc: "2.0",
      id: 901,
      method: "workspace/diagnostic/refresh",
    });
    await vi.waitFor(() => expect(pulls("/proj/same.ts")).toBe(2), {
      timeout: 3000,
    });
    await new Promise((r) => setTimeout(r, 50));

    expect(counts("/proj/same.ts")).toEqual({ errors: 2, warnings: 1 });
  });

  // The editor's host reconfigures it whenever a prop changes, as a tab
  // switch does; the squiggles and the counter went with each one, and no
  // new answer was asked for, so they stayed gone.
  it("keeps what the server found when the editor is reconfigured", async () => {
    const view = await open("/proj/kept.ts");
    await vi.waitFor(
      () => expect(counts("/proj/kept.ts")).toEqual({ errors: 2, warnings: 1 }),
      { timeout: 3000 },
    );
    const asked = pulls("/proj/kept.ts");

    view.dispatch({
      effects: StateEffect.reconfigure.of([
        handles[handles.length - 1].extension,
        diagnosticsReporter(() => "/proj/kept.ts"),
      ]),
    });

    expect({
      counter: counts("/proj/kept.ts"),
      squiggles: view.dom.querySelectorAll(".cm-lintRange").length,
      askedAgain: pulls("/proj/kept.ts") - asked,
    }).toEqual({
      counter: { errors: 2, warnings: 1 },
      squiggles: 3,
      askedAgain: 0,
    });
  });

  it("stops asking once the editor closes", async () => {
    const view = await open("/proj/closed.ts");
    view.destroy();
    views.splice(views.indexOf(view), 1);
    await new Promise((r) => setTimeout(r, 600));

    expect(pulls("/proj/closed.ts")).toBe(0);
  });
});
