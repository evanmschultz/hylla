// @vitest-environment jsdom

import { LOCAL_KEYS } from "@/lib/storageNames";
import { authority } from "@/modules/theme/themeDesk.test-support";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  type RenderResult,
  render,
  screen,
} from "@testing-library/react";
import type { ReactElement } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { stubBrowserGaps } from "./phoneShell.test-support";

/**
 * The phone build, as the phone runs it: its settings live in its own store
 * file, which holds no desktop theme, and the app (with its ThemeProvider)
 * mounts only once the lock opens. The store module picks its file from the
 * build mode at import, so every module comes from a graph loaded after the
 * mode is set.
 */
async function phoneGraph() {
  vi.stubEnv("MODE", "mobile");
  vi.resetModules();
  const [theme, link, routes, fast] = await Promise.all([
    import("@/modules/theme"),
    import("@/lib/remote/linkStatus"),
    import("./ipc/routes"),
    import("@/modules/theme/fastPath"),
  ]);
  return { ...theme, ...link, ...routes, ...fast };
}

// Each case loads a fresh graph, but the first load also transforms every
// module in it, and that cost is the file's, not one case's: paid here, at
// collection, it no longer eats the first case's time.
await phoneGraph();
vi.unstubAllEnvs();

/** The phone's own store files: the current one holds `rows`, the legacy one nothing. */
function phoneLocal(rows: [string, unknown][]): void {
  mockIPC((cmd, args) => {
    const a = args as { path?: string; rid?: number } | undefined;
    switch (cmd) {
      case "plugin:store|load":
        return a?.path === "hylla-settings.json" ? 2 : 1;
      case "plugin:store|entries":
        return a?.rid === 2 ? rows : [];
      // Loading settings carries old font rows forward, which writes.
      case "plugin:store|set":
      case "plugin:store|save":
        return null;
      case "plugin:event|listen":
        return 1;
      case "plugin:event|unlisten":
        return null;
      default:
        throw new Error(`the phone's IPC was asked for ${cmd}`);
    }
  });
}

/**
 * Vitest does not stop a case that timed out; its body runs on into the next
 * case's DOM. Every step checks the case's signal first, so a stopped case
 * goes no further.
 */
async function settle(signal: AbortSignal): Promise<void> {
  signal.throwIfAborted();
  await act(async () => {
    for (let i = 0; i < 10; i++) {
      await new Promise((r) => setTimeout(r, 0));
      signal.throwIfAborted();
    }
  });
}

afterEach(async () => {
  cleanup();
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
  // A case's paint must come from its own run, never from the one before.
  document.documentElement.removeAttribute("style");
});

describe("the kept desktop theme across an offline unlock on the phone", () => {
  // The phone's own settings never hold the desktop's theme: empty, they read
  // as the shipped default; a stale row is what a phone that once picked a
  // theme of its own would hold.
  const empty: [string, unknown][] = [];
  const stale: [string, unknown][] = [["themeId", "nord"]];
  it.for<[string, string, string[], [string, unknown][]]>([
    ["a custom theme", "desk-theme", ["desk-theme"], empty],
    ["a built-in theme", "gruvbox", [], empty],
    [
      "a custom theme over a stale phone row",
      "desk-theme",
      ["desk-theme"],
      stale,
    ],
  ])("keeps %s after the app mounts offline, and on the next cold start", async ([
    _label,
    selected,
    ids,
    rows,
  ], { signal }) => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    stubBrowserGaps();
    phoneLocal(rows);
    const g = await phoneGraph();
    signal.throwIfAborted();
    const { ThemeProvider, useTheme } = g;
    const ThemeId = () => (
      <output data-testid="theme-id">{useTheme().themeId}</output>
    );
    // Only this case's own trees: a global cleanup here would unmount the
    // next case's tree when this one ran past its timeout.
    const mounted = new Set<RenderResult>();
    const mount = (ui: ReactElement) => {
      signal.throwIfAborted();
      const view = render(ui);
      mounted.add(view);
      return view;
    };
    const unmount = (view: RenderResult) => {
      mounted.delete(view);
      view.unmount();
    };
    const desk = (id: string, revision: number, records: string[]) =>
      g.setRemoteInvoker(async <T,>(cmd: string): Promise<T> => {
        if (cmd === "theme_authority_snapshot") {
          return authority(revision, id, records) as T;
        }
        if (cmd === "plugin:event|listen") return 41 as T;
        if (cmd === "plugin:event|unlisten") return null as T;
        throw new Error(`the desktop was asked for ${cmd}`);
      });
    const root = document.documentElement;
    const background = () => root.style.getPropertyValue("--background");
    const keptId = () => localStorage.getItem(LOCAL_KEYS.themeId);

    try {
      // A launch with the link up adopts the desktop's theme.
      g.setLinkStatus("lost");
      const first = mount(
        <ThemeProvider>
          <ThemeId />
        </ThemeProvider>,
      );
      await settle(signal);
      desk(selected, 3, ids);
      act(() => g.setLinkStatus("live"));
      await settle(signal);
      expect(screen.getByTestId("theme-id").textContent).toBe(selected);
      const look = background();
      expect(look).not.toBe("");
      unmount(first);
      await settle(signal);

      // Cold start, desktop away: the lock screen paints the kept theme.
      g.setRemoteInvoker(null);
      g.forgetDesktopListeners();
      g.setLinkStatus("lost");
      root.removeAttribute("style");
      g.paintStoredTheme(root);
      expect(background()).toBe(look);

      // Unlock: the app and its ThemeProvider mount, still offline.
      const unlocked = mount(
        <ThemeProvider>
          <ThemeId />
        </ThemeProvider>,
      );
      await settle(signal);
      expect(screen.getByTestId("theme-id").textContent).toBe(selected);
      expect(background()).toBe(look);
      expect(keptId()).toBe(selected);
      unmount(unlocked);
      await settle(signal);

      // The next cold start still paints it.
      root.removeAttribute("style");
      g.paintStoredTheme(root);
      expect(background()).toBe(look);

      // Only the live desktop theme replaces it.
      mount(
        <ThemeProvider>
          <ThemeId />
        </ThemeProvider>,
      );
      await settle(signal);
      desk("desk-next", 4, ["desk-next"]);
      act(() => g.setLinkStatus("live"));
      await settle(signal);
      expect(screen.getByTestId("theme-id").textContent).toBe("desk-next");
      expect(keptId()).toBe("desk-next");
    } finally {
      for (const view of mounted) view.unmount();
      g.setRemoteInvoker(null);
      g.setLinkStatus("connecting");
      g.forgetDesktopListeners();
    }
  });
});
