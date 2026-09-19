// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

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
vi.mock("./WorkspaceEnvSelector", () => ({
  // Non-Windows: renders nothing, as on the phone.
  WorkspaceEnvSelector: () => null,
}));
vi.mock("@/components/ui/tooltip", () => ({
  Tooltip: ({ children }: { children: ReactNode }) => children,
  TooltipContent: () => null,
  TooltipTrigger: ({ children }: { children: ReactNode }) => children,
}));

import { COMPACT_MENU_POSITION, StatusBar } from "./StatusBar";

const base = {
  cwd: "/w",
  filePath: "/w/hv-note.txt",
  home: "/Users/x",
  onCd: () => {},
  onWorkspaceChange: () => {},
  onOpenMini: () => {},
  hasComposer: false,
  privateActive: false,
};

describe("compact status bar", () => {
  afterEach(cleanup);

  it("shows Save for a dirty file and runs the save path on tap", () => {
    const onSave = vi.fn();
    render(<StatusBar {...base} compact saveDirty onSave={onSave} />);
    const button = screen.getByRole("button", { name: "Save file" });
    // A button that took focus would drop the soft keyboard.
    const down = new MouseEvent("mousedown", { bubbles: true, cancelable: true });
    button.dispatchEvent(down);
    expect(down.defaultPrevented).toBe(true);
    fireEvent.click(button);
    expect(onSave).toHaveBeenCalledTimes(1);
  });

  it("hides Save when the file is clean", () => {
    render(<StatusBar {...base} compact saveDirty={false} onSave={vi.fn()} />);
    expect(screen.queryByRole("button", { name: "Save file" })).toBeNull();
  });

  it("desktop layout never renders the phone Save button", () => {
    render(<StatusBar {...base} saveDirty onSave={vi.fn()} />);
    expect(screen.queryByRole("button", { name: "Save file" })).toBeNull();
  });

  it("overflow menu collides inside the viewport", () => {
    expect(COMPACT_MENU_POSITION).toMatchObject({
      side: "top",
      align: "end",
      avoidCollisions: true,
      collisionPadding: 8,
      sticky: "always",
    });
  });

  it("overflow menu content is capped to the space Radix measured", () => {
    render(<StatusBar {...base} compact />);
    fireEvent.click(screen.getByRole("button", { name: "More status" }));
    const content = document.querySelector('[data-slot="popover-content"]');
    expect(content).not.toBeNull();
    const cls = content?.getAttribute("class") ?? "";
    expect(cls).toContain(
      "max-h-(--radix-popover-content-available-height)",
    );
    expect(cls).toContain(
      "max-w-(--radix-popover-content-available-width)",
    );
    expect(cls).toContain("overflow-y-auto");
  });

  it("overflow menu never opens as an empty bubble when every pill is idle", () => {
    render(<StatusBar {...base} compact />);
    fireEvent.click(screen.getByRole("button", { name: "More status" }));
    const note = screen.getByText("No status to report");
    // Shown by `only:` exactly when every sibling rendered nothing.
    expect(note.className).toContain("only:block");
    expect(note.parentElement?.children.length).toBe(1);
  });
});
