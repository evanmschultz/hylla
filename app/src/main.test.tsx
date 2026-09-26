// @vitest-environment jsdom

import { expect, it, vi } from "vitest";

const seen = vi.hoisted(() => ({ menuBlockedAtReap: null as boolean | null }));

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(async (cmd: string) => {
    if (cmd === "pty_close_all") {
      seen.menuBlockedAtReap = !document.body.dispatchEvent(
        new MouseEvent("contextmenu", { bubbles: true, cancelable: true }),
      );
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

// The main window's entry is the only one that reaps shells on load.
it("the main entry blocks the page menu before it reaps shells", async () => {
  const root = document.createElement("div");
  root.id = "root";
  document.body.append(root);

  await import("@/main");

  expect(seen.menuBlockedAtReap).toBe(true);
  const deep = document.createElement("span");
  root.append(deep);
  expect(
    deep.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, cancelable: true }),
    ),
  ).toBe(false);
});
