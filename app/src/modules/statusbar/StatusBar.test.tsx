// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { act, type ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

const tauri = vi.hoisted(() => ({
  invoke: vi.fn(
    async (cmd: string): Promise<unknown> =>
      cmd === "remote_connections"
        ? [{ connection: 3, deviceId: "0b", label: "iphone" }]
        : false,
  ),
  listen: vi.fn(async () => () => {}),
}));
vi.mock("@tauri-apps/api/core", () => ({ invoke: tauri.invoke }));
const settingsWindow = vi.hoisted(() => ({ open: vi.fn(async () => {}) }));
vi.mock("@/modules/settings/openSettingsWindow", () => ({
  openSettingsWindow: settingsWindow.open,
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: tauri.listen }));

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
vi.mock("./CwdBreadcrumb", () => ({
  CwdBreadcrumb: () => <span data-testid="path-line" />,
}));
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

import { COMPACT_MENU_POSITION, StatusBar, StatusDetails } from "./StatusBar";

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
    const down = new MouseEvent("mousedown", {
      bubbles: true,
      cancelable: true,
    });
    button.dispatchEvent(down);
    expect(down.defaultPrevented).toBe(true);
    fireEvent.click(button);
    expect(onSave).toHaveBeenCalledTimes(1);
  });

  it("hides Save when the file is clean", () => {
    render(<StatusBar {...base} compact saveDirty={false} onSave={vi.fn()} />);
    expect(screen.queryByRole("button", { name: "Save file" })).toBeNull();
  });

  // The phone names the terminal and the file at the top; a path squeezed in
  // beside Keys and Compose was clipped and said nothing new.
  it("draws no path line when told the screen already names the place", () => {
    render(<StatusBar {...base} compact showPath={false} />);
    expect(screen.queryByTestId("path-line")).toBeNull();
    expect(screen.getByRole("button", { name: "Status" })).toBeTruthy();
  });

  it("a narrow desktop window keeps its path line", () => {
    render(<StatusBar {...base} compact />);
    expect(screen.getByTestId("path-line")).toBeTruthy();
  });

  it("desktop layout never renders the phone Save button", () => {
    render(<StatusBar {...base} saveDirty onSave={vi.fn()} />);
    expect(screen.queryByRole("button", { name: "Save file" })).toBeNull();
  });

  // The dot is a privacy indicator, so its presence is the feature. Nothing
  // else notices if the desktop bar stops mounting it.
  it("shows the phone-link dot while a phone is on the link", async () => {
    await act(async () => {
      render(<StatusBar {...base} />);
    });
    expect(screen.getByTestId("phone-link").textContent).toBe(
      "iphone connected",
    );
  });

  it("shows a pairing fault and opens the Pairing settings from it", async () => {
    const fault = "Pairing is off: settings could not be read.";
    tauri.invoke.mockImplementation(async (cmd: string) =>
      cmd === "remote_link_fault" ? fault : false,
    );
    try {
      await act(async () => {
        render(<StatusBar {...base} />);
      });
      fireEvent.click(screen.getByRole("button", { name: "Pairing error" }));
      fireEvent.click(screen.getByRole("button", { name: "Open settings" }));

      expect({
        announced: screen.getByRole("alert").textContent,
        opened: settingsWindow.open.mock.calls,
      }).toEqual({ announced: fault, opened: [["pairing"]] });
    } finally {
      tauri.invoke.mockReset();
      tauri.invoke.mockImplementation(async (cmd: string) =>
        cmd === "remote_connections"
          ? [{ connection: 3, deviceId: "0b", label: "iphone" }]
          : false,
      );
    }
  });

  it("leaves the dot to the phone's own shell at compact width", async () => {
    await act(async () => {
      render(<StatusBar {...base} compact />);
    });
    expect(screen.queryByTestId("phone-link")).toBeNull();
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
    fireEvent.click(screen.getByRole("button", { name: "Status" }));
    const content = document.querySelector('[data-slot="popover-content"]');
    expect(content).not.toBeNull();
    const cls = content?.getAttribute("class") ?? "";
    expect(cls).toContain("max-h-(--radix-popover-content-available-height)");
    expect(cls).toContain("max-w-(--radix-popover-content-available-width)");
    expect(cls).toContain("overflow-y-auto");
  });

  /**
   * On the phone the header's More holds Status, in a word, on every screen;
   * the strip holds only what the screen puts in it, and a screen that puts
   * nothing there (the board, the graph, a PDF) gets the row back.
   */
  it("on the phone the strip draws no Status button and says it holds nothing of its own", () => {
    render(<StatusBar {...base} compact showPath={false} showStatus={false} />);
    expect(screen.queryByRole("button", { name: "Status" })).toBeNull();
    expect(
      screen.getByTestId("phone-status-strip").hasAttribute("data-strip-own"),
    ).toBe(false);
  });

  it.each([
    ["an unsaved file's Save", { saveDirty: true, onSave: () => {} }],
    ["a private tab's mark", { privateActive: true }],
    ["a path line", { showPath: true }],
    ["the Status button", { showStatus: true }],
  ])("a strip holding %s says it holds something of its own", (_, own) => {
    render(
      <StatusBar
        {...base}
        compact
        showPath={false}
        showStatus={false}
        {...own}
      />,
    );
    expect(
      screen.getByTestId("phone-status-strip").hasAttribute("data-strip-own"),
    ).toBe(true);
  });

  it("the status details stand alone, and say when there is nothing to report", () => {
    render(
      <StatusDetails
        filePath={null}
        onWorkspaceChange={() => {}}
        onOpenMini={() => {}}
        hasComposer={false}
      />,
    );
    const note = screen.getByText("No status to report");
    expect(note.className).toContain("only:block");
    expect(note.parentElement?.children.length).toBe(1);
  });

  it("overflow menu never opens as an empty bubble when every pill is idle", () => {
    render(<StatusBar {...base} compact />);
    fireEvent.click(screen.getByRole("button", { name: "Status" }));
    const note = screen.getByText("No status to report");
    // Shown by `only:` exactly when every sibling rendered nothing.
    expect(note.className).toContain("only:block");
    expect(note.parentElement?.children.length).toBe(1);
  });
});
