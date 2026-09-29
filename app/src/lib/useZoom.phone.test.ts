// @vitest-environment jsdom
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { isPhoneLocal } from "@/mobile/ipc/routes";
import { cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// The phone shell's own Tauri answers `plugin:webview|…` (the phone IPC shim
// keeps that whole plugin local). Tauri 2.11.5 registers these webview
// commands only under `#[cfg(desktop)]` (tauri/src/webview/plugin.rs,
// `invoke_handler`), so on iOS they do not exist and an invoke of one rejects.
const DESKTOP_ONLY_WEBVIEW_COMMANDS = new Set([
  "create_webview",
  "webview_position",
  "webview_size",
  "webview_close",
  "set_webview_size",
  "set_webview_position",
  "set_webview_focus",
  "set_webview_auto_resize",
  "set_webview_background_color",
  "set_webview_zoom",
  "webview_hide",
  "webview_show",
  "print",
  "clear_all_browsing_data",
  "reparent",
]);

// The phone shell's own commands, read from the handler list it ships, so a
// name the app calls and the shell never registered fails here.
function phoneShellCommands(): Set<string> {
  const here = dirname(fileURLToPath(import.meta.url));
  const lib = readFileSync(
    resolve(here, "../../../mobile/src-tauri/src/lib.rs"),
    "utf8",
  );
  const shipped = lib.slice(lib.indexOf("fn shipped"));
  const list = shipped.match(/generate_handler!\[([^\]]*)\]/);
  if (!list) throw new Error("no handler list in the phone shell");
  return new Set(
    list[1]
      .split(",")
      .map((s) => s.trim().split("::").pop() ?? "")
      .filter(Boolean),
  );
}

const PHONE_COMMANDS = phoneShellCommands();

const phone = vi.hoisted(() => ({
  invoked: [] as string[],
  args: [] as unknown[],
}));
const toasts = vi.hoisted(() => ({ errors: [] as unknown[] }));

vi.mock("@/lib/hylla/transport", () => ({ isTauriRuntime: () => true }));
vi.mock("@/modules/settings/settingsSheet", () => ({
  isPhoneBuild: () => true,
}));
vi.mock("sonner", () => ({
  toast: { error: (m: unknown) => toasts.errors.push(m) },
}));
vi.mock("@/lib/appStore", () => ({
  appStore: () => ({
    async set() {},
    async save() {},
    async entries() {
      return [];
    },
  }),
}));
vi.mock("@tauri-apps/api/event", () => ({
  emit: async () => {},
  listen: async () => () => {},
}));

/** What the phone's Tauri does with a command the app sends it. */
function phoneAnswers(cmd: string): void {
  if (!isPhoneLocal(cmd)) {
    // The shim would send it to the desktop, whose zoom is not this phone's.
    throw `${cmd} went to the desktop`;
  }
  if (cmd.startsWith("plugin:")) {
    const [plugin, name] = cmd.slice("plugin:".length).split("|");
    if (plugin === "webview" && DESKTOP_ONLY_WEBVIEW_COMMANDS.has(name)) {
      throw `${plugin}.${name} not found`;
    }
    return;
  }
  if (!PHONE_COMMANDS.has(cmd)) throw `command ${cmd} not found`;
}

beforeEach(() => {
  phone.invoked = [];
  phone.args = [];
  toasts.errors = [];
  document.documentElement.style.removeProperty("--app-zoom");
  vi.spyOn(console, "error").mockImplementation(() => {});
  (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ =
    {
      metadata: {
        currentWindow: { label: "main" },
        currentWebview: { label: "main" },
      },
      async invoke(cmd: string, args: unknown) {
        phone.invoked.push(cmd);
        phone.args.push(args);
        phoneAnswers(cmd);
        return undefined;
      },
    };
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("zoom on the phone", () => {
  it("reads the shell's handler list, so the oracle can refuse", () => {
    expect(PHONE_COMMANDS.has("phone_unlock")).toBe(true);
    expect(() => phoneAnswers("plugin:webview|set_webview_zoom")).toThrow();
    expect(() => phoneAnswers("no_such_command")).toThrow();
  });

  it("zooms through a command the phone's Tauri actually registers", async () => {
    const { applyWebviewZoom, useWebviewZoom } = await import("./useZoom");
    await expect(applyWebviewZoom(1.5)).resolves.toBeUndefined();
    expect(useWebviewZoom.getState()).toEqual({ applied: 1.5, error: null });
    expect(phone.invoked).toEqual(["phone_set_zoom"]);
    expect(phone.args).toEqual([{ value: 1.5 }]);
  });

  it("opens at 100% without an error toast", async () => {
    const { usePreferencesStore } = await import(
      "@/modules/settings/preferences"
    );
    const { useApplyZoom } = await import("./useZoom");
    usePreferencesStore.setState({ zoomLevel: 1, hydrated: true });
    renderHook(() => useApplyZoom());
    await waitFor(() => expect(phone.invoked.length).toBeGreaterThan(0));
    await new Promise((r) => setTimeout(r, 20));
    expect(toasts.errors).toEqual([]);
  });
});
