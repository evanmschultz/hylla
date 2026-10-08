// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/modules/settings/openSettingsWindow", () => ({
  openSettingsWindow: vi.fn(async () => {}),
}));
vi.mock("@/modules/ai", () => ({
  useChatStore: (sel: (s: object) => unknown) =>
    sel({ panelOpen: false, openPanel: () => {} }),
}));
vi.mock("@/modules/ai/components/AgentStatusPill", () => ({
  AgentStatusPill: () => null,
}));
vi.mock("@/modules/ai/components/AiStatusBarControls", () => ({
  AiOpenButton: () => null,
  AiStatusBarControls: () => null,
}));
vi.mock("@/modules/lsp", () => ({ LspStatusPill: () => null }));
vi.mock("./CwdBreadcrumb", () => ({ CwdBreadcrumb: () => null }));
vi.mock("./DiagnosticsBadge", () => ({ DiagnosticsBadge: () => null }));
vi.mock("./WorkspaceEnvSelector", () => ({ WorkspaceEnvSelector: () => null }));
// jsdom has no ResizeObserver; the real popover measures its trigger with one.
(globalThis as Record<string, unknown>).ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
};

// The real availability module: this is the shipped build's answer.
import { AI_CHAT_ON_THIS_BUILD } from "@/modules/ai/lib/availability";
import { StatusBar } from "./StatusBar";

const base = {
  cwd: "/w",
  filePath: null,
  home: "/Users/x",
  onCd: () => {},
  onWorkspaceChange: () => {},
  onOpenMini: () => {},
  hasComposer: false,
};

// The phone indicators are the real ones: a desktop with no phone, no fault
// and nothing waiting answers each of them, so they render nothing.
beforeEach(() => {
  mockIPC(
    (cmd) => {
      switch (cmd) {
        case "remote_connections":
        case "remote_pair_requests":
          return [];
        case "remote_paused":
          return false;
        case "remote_link_fault":
          return null;
      }
      throw new Error(`unanswered command: ${cmd}`);
    },
    { shouldMockEvents: true },
  );
});

afterEach(async () => {
  cleanup();
  // Each indicator's unlisten reaches the mock before it goes.
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

// With the chat off, nothing in the app reads terminal output for a model, so
// a label about AI would describe a feature that is not there and imply that
// ordinary terminals ARE sent to one.
describe("the private terminal pill on a build without the chat", () => {
  it("the shipped build has the chat off", () => {
    expect(AI_CHAT_ON_THIS_BUILD).toBe(false);
  });

  it("desktop: the pill and its detail say what is true, and never AI", () => {
    render(<StatusBar {...base} privateActive />);
    // Control: the pill rendered, so a missing AI word means something.
    const pill = screen.getByRole("button", { name: "Private: not saved" });
    fireEvent.click(pill);
    expect(screen.getByText(/won't come back after a restart/)).toBeTruthy();
    expect(document.body.textContent).not.toMatch(/\bAI\b|model/i);
  });

  // A button that does nothing on Enter is a lie to a screen reader: pressing
  // the pill must show its detail, and say that it did.
  it("desktop: pressing the pill shows its detail and reports it open", () => {
    render(<StatusBar {...base} privateActive />);
    const pill = screen.getByRole("button", { name: "Private: not saved" });
    expect(pill.tabIndex).toBe(0);
    expect(pill.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByText(/won't come back after a restart/)).toBeNull();
    fireEvent.click(pill);
    expect(pill.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByText(/won't come back after a restart/)).toBeTruthy();
  });

  it("phone: the icon's accessible name says what is true, and never AI", () => {
    const view = render(<StatusBar {...base} compact privateActive />);
    const icon = view.container.querySelector("footer [aria-label^='Private']");
    expect(icon?.getAttribute("aria-label")).toBe("Private: not saved");
    expect(icon?.getAttribute("role")).toBe("img");
  });

  it("control: an ordinary terminal shows no private pill", () => {
    const view = render(<StatusBar {...base} privateActive={false} />);
    expect(view.container.textContent).not.toMatch(/Private/);
  });
});
