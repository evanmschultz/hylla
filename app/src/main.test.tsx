// @vitest-environment jsdom

import { expect, it, vi } from "vitest";

const seen = vi.hoisted(() => ({
  menuBlockedAtDetach: null as boolean | null,
  calls: [] as string[],
}));

// The desktop answers through Tauri's own IPC mock, at the true boundary;
// the entry, the app and everything they import run for real.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC((cmd) => {
    seen.calls.push(cmd);
    if (cmd === "pty_detach_all") {
      seen.menuBlockedAtDetach = !document.body.dispatchEvent(
        new MouseEvent("contextmenu", { bubbles: true, cancelable: true }),
      );
      return { live: [4, 7], closed: [2], ended: "stopped" };
    }
    return null;
  });
});

// The entry's own imports, transformed while collecting where no test timeout
// runs; the spec then pays only for `main` itself, whose import is the subject.
import "@xterm/xterm/css/xterm.css";
import "./styles/globals.css";
import "@/lib/pageMenuGuard";
import "@/lib/platform";
import "@/app/App";

// Only the render into the page is held back: the subject is what the entry
// does before it.
vi.mock("react-dom/client", () => ({
  default: { createRoot: () => ({ render: () => {} }) },
}));

// The main window's entry is the only one that owns desktop shells on load.
it("a load detaches live shells for reattach and never kills them", async () => {
  const root = document.createElement("div");
  root.id = "root";
  document.body.append(root);

  // The entry shows the window on timers. Left real, they outlive this file's
  // page on a loaded worker and fire against a torn-down jsdom; held here,
  // they run now, while the page still exists.
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
  await import("@/main");
  const { liveAtBoot, bootShells } = await import(
    "@/modules/terminal/lib/reattach"
  );

  expect(seen.calls).toContain("pty_detach_all");
  expect(seen.calls).not.toContain("pty_reap_unclaimed");
  expect(seen.calls).not.toContain("pty_close");
  expect([...liveAtBoot()]).toEqual([4, 7]);
  expect(bootShells()).toEqual({
    kind: "read",
    live: new Set([4, 7]),
    closed: new Set([2]),
    ended: "stopped",
  });
  expect(seen.menuBlockedAtDetach).toBe(true);
  const deep = document.createElement("span");
  root.append(deep);
  expect(
    deep.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, cancelable: true }),
    ),
  ).toBe(false);

  await vi.runOnlyPendingTimersAsync();
  expect(vi.getTimerCount()).toBe(0);
  vi.useRealTimers();
  expect(seen.calls).toContain("plugin:window|show");
});
