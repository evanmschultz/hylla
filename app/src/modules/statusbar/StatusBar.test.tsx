// @vitest-environment jsdom

import { useDiagnosticsStore } from "@/modules/editor";
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { act } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { COMPACT_MENU_POSITION, StatusBar } from "./StatusBar";

// The bar, its pills, its breadcrumb and the settings opener run for real;
// only the desktop answers, through Tauri's own IPC mock. Installed before any
// module loads: the terminal session listens for agent signals as it imports.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockIPC(() => null, { shouldMockEvents: true });
});

// jsdom has no ResizeObserver; the real popover measures its trigger with one.
(globalThis as Record<string, unknown>).ResizeObserver = class {
  observe() {}
  unobserve() {}
  disconnect() {}
};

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

type Desktop = {
  connections?: unknown;
  fault?: unknown;
};

/**
 * The desktop as the webview reaches it over IPC. Every command the bar sends
 * is recorded; one this table does not answer fails the read, loudly.
 */
function desktop({ connections = [], fault = null }: Desktop = {}) {
  const calls: { cmd: string; args: unknown }[] = [];
  mockIPC(
    (cmd, args) => {
      calls.push({ cmd, args });
      switch (cmd) {
        case "remote_connections":
          return connections;
        case "remote_pair_requests":
          return [];
        case "remote_paused":
          return false;
        case "remote_link_fault":
          return fault;
        case "open_settings_window":
          return null;
      }
      throw new Error(`unanswered command: ${cmd}`);
    },
    { shouldMockEvents: true },
  );
  return calls;
}

afterEach(async () => {
  cleanup();
  // Each indicator's unlisten reaches the mock before it goes.
  await new Promise((r) => setTimeout(r, 0));
  clearMocks();
});

const PHONE = { connection: 3, deviceId: "0b", label: "iphone" };

describe("compact status bar", () => {
  it("shows Save for a dirty file and runs the save path on tap", () => {
    desktop();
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
    desktop();
    render(<StatusBar {...base} compact saveDirty={false} onSave={vi.fn()} />);
    expect(screen.queryByRole("button", { name: "Save file" })).toBeNull();
  });

  // The phone names the terminal and the file at the top; a path squeezed in
  // beside Keys and Compose was clipped and said nothing new.
  it("draws no path line when told the screen already names the place", () => {
    desktop();
    render(<StatusBar {...base} compact showPath={false} />);
    expect({
      path: screen.queryByRole("navigation", { name: "breadcrumb" }),
      name: screen.queryByText("hv-note.txt"),
    }).toEqual({ path: null, name: null });
    expect(screen.getByRole("button", { name: "Status" })).toBeTruthy();
  });

  it("a narrow desktop window keeps its path line", () => {
    desktop();
    render(<StatusBar {...base} compact />);
    const path = screen.getByRole("navigation", { name: "breadcrumb" });
    expect(path.textContent).toContain("hv-note.txt");
  });

  it("desktop layout never renders the phone Save button", async () => {
    desktop();
    await act(async () => {
      render(<StatusBar {...base} saveDirty onSave={vi.fn()} />);
    });
    expect(screen.queryByRole("button", { name: "Save file" })).toBeNull();
  });

  // The dot is a privacy indicator, so its presence is the feature. Nothing
  // else notices if the desktop bar stops mounting it.
  it("shows the phone-link dot while a phone is on the link", async () => {
    desktop({ connections: [PHONE] });
    await act(async () => {
      render(<StatusBar {...base} />);
    });
    expect(screen.getByTestId("phone-link").textContent).toBe(
      "iphone connected",
    );
  });

  it("control: no phone on the link draws no dot", async () => {
    desktop();
    await act(async () => {
      render(<StatusBar {...base} />);
    });
    expect(screen.queryByTestId("phone-link")).toBeNull();
  });

  it("shows a pairing fault and opens the Pairing settings window from it", async () => {
    const fault = "Pairing is off: settings could not be read.";
    const calls = desktop({ fault });
    await act(async () => {
      render(<StatusBar {...base} />);
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Pairing error" }));
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Open settings" }));
    });

    expect({
      announced: screen.getByRole("alert").textContent,
      opened: calls
        .filter((c) => c.cmd === "open_settings_window")
        .map((c) => c.args),
    }).toEqual({ announced: fault, opened: [{ tab: "pairing" }] });
  });

  it("leaves the dot to the phone's own shell at compact width", async () => {
    const calls = desktop({ connections: [PHONE] });
    await act(async () => {
      render(<StatusBar {...base} compact />);
    });
    expect(screen.queryByTestId("phone-link")).toBeNull();
    // Control: the bar did not ask the desktop about a phone it never shows.
    expect(calls.map((c) => c.cmd)).not.toContain("remote_connections");
  });

  it("counts the open file's problems, and no other file's", async () => {
    desktop();
    const { report } = useDiagnosticsStore.getState();
    report("/w/hv-note.txt", { errors: 2, warnings: 1 });
    report("/w/other.txt", { errors: 9, warnings: 9 });
    try {
      render(<StatusBar {...base} />);
      await act(async () => {});
      const badge = screen.getByTestId("diagnostics-badge");
      const count = (kind: string) =>
        within(badge).queryByTestId(`diagnostics-${kind}`)?.textContent;
      expect({
        errors: count("errors"),
        warnings: count("warnings"),
        spoken: within(badge).getByText("2 errors, 1 warning").className,
        drawnHidden: [...badge.querySelectorAll('[aria-hidden="true"]')]
          .map((n) => n.textContent)
          .filter((t) => t !== ""),
      }).toEqual({
        errors: "2",
        warnings: "1",
        spoken: "sr-only",
        drawnHidden: ["2", "1"],
      });
    } finally {
      report("/w/hv-note.txt", null);
      report("/w/other.txt", null);
    }
  });

  it("says one of each count as one, and leaves out a count of none", async () => {
    desktop();
    const { report } = useDiagnosticsStore.getState();
    const spoken = async (errors: number, warnings: number) => {
      report("/w/hv-note.txt", { errors, warnings });
      const view = render(<StatusBar {...base} />);
      await act(async () => {});
      const badge = screen.queryByTestId("diagnostics-badge");
      const said = badge?.querySelector(".sr-only")?.textContent ?? null;
      view.unmount();
      return said;
    };
    try {
      expect([
        await spoken(1, 0),
        await spoken(0, 3),
        await spoken(1, 1),
        await spoken(0, 0),
      ]).toEqual(["1 error", "3 warnings", "1 error, 1 warning", null]);
    } finally {
      report("/w/hv-note.txt", null);
    }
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
    desktop();
    render(<StatusBar {...base} compact />);
    fireEvent.click(screen.getByRole("button", { name: "Status" }));
    const content = document.querySelector('[data-slot="popover-content"]');
    expect(content).not.toBeNull();
    const cls = content?.getAttribute("class") ?? "";
    expect(cls).toContain("max-h-(--radix-popover-content-available-height)");
    expect(cls).toContain("max-w-(--radix-popover-content-available-width)");
    expect(cls).toContain("overflow-y-auto");
  });

  it("overflow menu never opens as an empty bubble when every pill is idle", () => {
    desktop();
    render(<StatusBar {...base} compact />);
    fireEvent.click(screen.getByRole("button", { name: "Status" }));
    const note = screen.getByText("No status to report");
    // Shown by `only:` exactly when every sibling rendered nothing.
    expect(note.className).toContain("only:block");
    expect(note.parentElement?.children.length).toBe(1);
  });
});
