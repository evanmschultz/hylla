// @vitest-environment jsdom

import { expect, it, vi } from "vitest";
// The entry's own imports, transformed while collecting where no test timeout
// runs; the spec then pays only for `main` itself, whose import is the subject.
import "@xterm/xterm/css/xterm.css";
import "./styles/globals.css";
import "@/lib/pageMenuGuard";
import "@/lib/platform";

const seen = vi.hoisted(() => ({
  menuBlockedAtDetach: null as boolean | null,
  calls: [] as string[],
}));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string) => {
    seen.calls.push(cmd);
    if (cmd === "pty_detach_all") {
      seen.menuBlockedAtDetach = !document.body.dispatchEvent(
        new MouseEvent("contextmenu", { bubbles: true, cancelable: true }),
      );
      return [4, 7];
    }
    return null;
  }),
}));
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ show: async () => {} }),
}));
vi.mock("@/lib/launchDir", () => ({ initLaunchDir: async () => {} }));
vi.mock("@/app/App", () => ({ default: () => null }));
vi.mock("react-dom/client", () => ({
  default: { createRoot: () => ({ render: () => {} }) },
}));

// The main window's entry is the only one that owns desktop shells on load.
it("a load detaches live shells for reattach and never kills them", async () => {
  const root = document.createElement("div");
  root.id = "root";
  document.body.append(root);

  await import("@/main");
  const { liveAtBoot } = await import("@/modules/terminal/lib/reattach");

  expect(seen.calls).toContain("pty_detach_all");
  expect(seen.calls).not.toContain("pty_reap_unclaimed");
  expect(seen.calls).not.toContain("pty_close");
  expect([...liveAtBoot()]).toEqual([4, 7]);
  expect(seen.menuBlockedAtDetach).toBe(true);
  const deep = document.createElement("span");
  root.append(deep);
  expect(
    deep.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, cancelable: true }),
    ),
  ).toBe(false);
});
