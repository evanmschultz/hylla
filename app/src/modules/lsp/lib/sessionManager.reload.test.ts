// @vitest-environment jsdom
import { usePreferencesStore } from "@/modules/settings/preferences";
import { useWorkspaceEnvStore } from "@/modules/workspace";
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// A reload ends the page but not the language servers it started: each one
// goes on answering into a callback the new page never had, and keeps
// running until Hylla quits. The page keeps its own record of what it
// started, so the page that replaces it stops them. The session manager, the
// client and the transport are real; only the desktop answers, through
// Tauri's own IPC mock, and its servers answer `initialize` and nothing else.

type Sent = { cmd: string; args: Record<string, unknown> };

/** What this desktop answers differently from one where every server starts. */
type Desk = {
  /** Where `lsp_detect` finds the server, or null for not found. */
  detect?: string | null;
  /** The project folder `lsp_resolve_root` answers, or what it throws. */
  root?: () => string | null;
  /** When set, `lsp_spawn` refuses with these words, as the desktop does. */
  refuse?: () => string | null;
};

function desktop(desk: Desk = {}): Sent[] {
  const sent: Sent[] = [];
  let next = 40;
  let replies = 0;
  const channels = new Map<number, number>();
  mockWindows("main");
  mockIPC(
    (cmd, raw) => {
      const args = (raw ?? {}) as Record<string, unknown>;
      sent.push({ cmd, args });
      switch (cmd) {
        case "lsp_detect":
          return desk.detect === undefined
            ? "/opt/homebrew/bin/tsc"
            : desk.detect;
        case "lsp_resolve_root":
          return desk.root ? desk.root() : "/proj";
        case "lsp_host_pid":
          return 1;
        case "lsp_spawn": {
          const refused = desk.refuse?.() ?? null;
          if (refused !== null) throw refused;
          const id = next++;
          channels.set(id, (args.onMessage as { id: number }).id);
          return id;
        }
        case "lsp_send": {
          const msg = JSON.parse(String(args.message));
          if (msg.method === "initialize") {
            const channel = channels.get(Number(args.id)) ?? 0;
            const reply = new TextEncoder().encode(
              JSON.stringify({
                jsonrpc: "2.0",
                id: msg.id,
                result: { capabilities: {} },
              }),
            ).buffer;
            queueMicrotask(() =>
              (
                window as unknown as {
                  __TAURI_INTERNALS__: {
                    runCallback: (id: number, data: unknown) => void;
                  };
                }
              ).__TAURI_INTERNALS__.runCallback(channel, {
                index: replies++,
                message: reply,
              }),
            );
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
  return sent;
}

const kills = (sent: Sent[]) =>
  sent.filter((s) => s.cmd === "lsp_kill").map((s) => s.args.id);

/** A fresh page: the session manager as a newly loaded page imports it. */
async function page() {
  vi.resetModules();
  const prefs = await import("@/modules/settings/preferences");
  prefs.usePreferencesStore.setState({
    lspActivation: { typescript: "enabled" },
  });
  const ws = await import("@/modules/workspace");
  ws.useWorkspaceEnvStore.getState().setEnv({ kind: "local" });
  return import("./sessionManager");
}

beforeEach(() => {
  sessionStorage.clear();
  usePreferencesStore.setState({ lspActivation: { typescript: "enabled" } });
  useWorkspaceEnvStore.getState().setEnv({ kind: "local" });
});

afterEach(async () => {
  // Every page this test loaded goes, as a window's pages do.
  window.dispatchEvent(new Event("pagehide"));
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

describe("language servers across a reload", () => {
  it("the page after a reload stops every server the page before it started", async () => {
    const before = desktop();
    const first = await page();
    const a = await first.acquireDocExtension("/proj/a.ts", "ts");
    if (!a) throw new Error("no session");
    const started = before
      .filter((s) => s.cmd === "lsp_spawn")
      .map((_, i) => 40 + i);

    // The reload: the old page's module state is gone, its storage is not.
    const after = desktop();
    const second = await page();
    await second.reaped;

    expect({ started, killed: kills(after) }).toEqual({
      started: [40],
      killed: [40],
    });
  });

  it("a server the page stopped itself is not stopped again", async () => {
    const sent = desktop();
    const mod = await page();
    const h = await mod.acquireDocExtension("/proj/b.ts", "ts");
    if (!h) throw new Error("no session");
    await mod.stopPresetSessions("typescript");
    const byPage = kills(sent);

    const after = desktop();
    const next = await page();
    await next.reaped;

    expect({ byPage, afterReload: kills(after) }).toEqual({
      byPage: [40],
      afterReload: [],
    });
  });

  it("a first load with nothing recorded stops nothing", async () => {
    const sent = desktop();
    const mod = await page();
    await mod.reaped;
    expect(kills(sent)).toEqual([]);
  });

  // After a relaunch the desktop has given Hylla only the folders the restored
  // terminals sit in, so a restored file's project folder above them is
  // refused: the server never ran, and nothing may call that a crash.
  it("a server the desktop refuses to start says why every time, never as a crash, and starts on Restart once allowed", async () => {
    const REFUSAL = "cwd is outside the authorized workspace: /proj";
    let refuse: string | null = REFUSAL;
    desktop({ refuse: () => refuse });
    const mod = await page();
    const { useLspRuntimeStore } = await import("./runtimeStore");
    const { toast } = await import("sonner");
    const toasted = vi.spyOn(toast, "error");
    const why = () => useLspRuntimeStore.getState().unserved["/proj/a.ts"];
    vi.spyOn(console, "warn").mockImplementation(() => {});

    const said: unknown[] = [];
    for (let i = 0; i < 4; i++) {
      expect(await mod.acquireDocExtension("/proj/a.ts", "ts")).toBeNull();
      said.push(why());
    }
    // The person is told the one step that works; the desktop's own words
    // stay behind Details.
    expect(said).toEqual(
      Array(4).fill({
        why: "Hylla can't start the TypeScript language server for this file because its project folder isn't open: /proj. Open a terminal in that folder, then press Restart.",
        details: REFUSAL,
      }),
    );
    expect(toasted.mock.calls[0]).toEqual([
      "Can't start the TypeScript language server",
      {
        description:
          "Its project folder isn't open: /proj. Open a terminal in that folder, then press Restart.",
      },
    ]);
    // A refusal is not retried by itself, so it never spins.
    expect(useLspRuntimeStore.getState().generations.typescript ?? 0).toBe(0);

    refuse = null;
    await mod.restartPresetSessions("typescript");
    const h = await mod.acquireDocExtension("/proj/a.ts", "ts");
    expect(h).not.toBeNull();
    expect(why()).toBeUndefined();
  });

  it("every other way a file gets no server says why, in words", async () => {
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const cases: [string, Desk, string, string][] = [
      [
        "no server for the language",
        {},
        "md",
        "No language server is set up for md files.",
      ],
      [
        "not found on the PATH",
        { detect: null },
        "ts",
        "Hylla found no tsc on your PATH.",
      ],
      [
        "no project folder",
        { root: () => null },
        "ts",
        "No project folder found. TypeScript needs one of tsconfig.json, jsconfig.json, package.json in a folder above this file, below your home folder.",
      ],
      [
        "the folder lookup failed",
        {
          root: () => {
            throw "permission denied";
          },
        },
        "ts",
        "Hylla could not look for this file's project folder: permission denied",
      ],
      [
        "the server failed to start",
        { refuse: () => "spawn failed: boom" },
        "ts",
        "Hylla could not start the TypeScript language server in /proj. Press Restart to try again.",
      ],
    ];
    const got: string[] = [];
    for (const [, desk, lang] of cases) {
      desktop(desk);
      const mod = await page();
      const { useLspRuntimeStore } = await import("./runtimeStore");
      expect(await mod.acquireDocExtension("/proj/x.ts", lang)).toBeNull();
      got.push(useLspRuntimeStore.getState().unserved["/proj/x.ts"]?.why ?? "");
    }
    expect(got).toEqual(cases.map((c) => c[3]));
  });

  it("the page asks every server it started to stop as it goes", async () => {
    const sent = desktop();
    const mod = await page();
    const h = await mod.acquireDocExtension("/proj/c.ts", "ts");
    if (!h) throw new Error("no session");

    window.dispatchEvent(new Event("pagehide"));

    expect(kills(sent)).toEqual([40]);
  });
});
