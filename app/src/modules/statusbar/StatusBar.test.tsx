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

import { StatusBar } from "./StatusBar";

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

  // DL-559 item 2: the phone's status strip is gone. What stays is the
  // terminal's own row: who holds it, its keys, and an editor's Save. The
  // status its menu held is in the sidebar.
  it("is the terminal's own row on the phone: no path, no status menu", () => {
    render(<StatusBar {...base} compact />);
    expect(screen.queryByTestId("path-line")).toBeNull();
    expect(screen.queryByRole("button", { name: "Status" })).toBeNull();
    expect(screen.queryByTestId("status-more")).toBeNull();
    const row = screen.getByTestId("phone-status-strip");
    expect(row.querySelector("[data-keys-slot]")).not.toBeNull();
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
});
