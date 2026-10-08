// @vitest-environment jsdom

import { desktop } from "@/features/kanban/desktop.test-support";
import type { FileTrustRow, TrustedPath } from "@/lib/hylla";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TrustedFoldersSection } from "./TrustedFoldersSection";

// The section and Hylla's own client run for real; only the desktop answers,
// through Tauri's own IPC mock, as its trust commands do. Installed before
// any module loads: some ask the desktop as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null);
});

afterEach(() => {
  cleanup();
  clearMocks();
});

/**
 * The desktop holding these folder and file decisions. `fail` names a command
 * that refuses with the given words, once.
 */
function desk(
  start: TrustedPath[],
  startFiles: FileTrustRow[] = [],
  fail: Record<string, string> = {},
) {
  const rows = { current: start };
  const files = { current: startFiles };
  const refusing = (cmd: string) => {
    const why = fail[cmd];
    if (why === undefined) return;
    delete fail[cmd];
    throw why;
  };
  const d = desktop({
    // The desktop's folder list: `decided_at` as RFC 3339.
    hylla_trust_list: () => {
      refusing("hylla_trust_list");
      return {
        items: rows.current.map((r) => ({
          ...r,
          decided_at: new Date(r.decided_at * 1000).toISOString(),
        })),
        truncated: false,
      };
    },
    hylla_trust_revoke: ({ path }) => {
      refusing("hylla_trust_revoke");
      const before = rows.current.length;
      rows.current = rows.current.filter((r) => r.path !== path);
      return rows.current.length < before;
    },
    hylla_file_trust_list: () => {
      refusing("hylla_file_trust_list");
      return files.current;
    },
    hylla_file_trust_revoke: ({ path }) => {
      const before = files.current.length;
      files.current = files.current.filter((r) => r.path !== path);
      return files.current.length < before;
    },
  });
  return {
    client: d.client,
    revoked: (cmd: string) => d.calls(cmd).map((a) => a.path),
  };
}

async function mount(d: ReturnType<typeof desk>) {
  await act(async () => {
    render(<TrustedFoldersSection client={d.client} />);
  });
}

const DENIED: TrustedPath = {
  path: "/w/secret",
  kind: "repo",
  decision: "denied",
  decided_at: 1_790_000_000,
};
const TRUSTED: TrustedPath = {
  path: "/w/repo",
  kind: "repo",
  decision: "trusted",
  decided_at: 1_790_000_000,
};

describe("TrustedFoldersSection", () => {
  it("lists each decision in plain words", async () => {
    await mount(desk([DENIED, TRUSTED]));
    const rows = screen.getAllByTestId("trusted-folder-row");
    expect(rows.map((r) => r.getAttribute("data-path"))).toEqual([
      "/w/secret",
      "/w/repo",
    ]);
    expect(rows[0].textContent).toContain("Not trusted");
    expect(rows[1].textContent).toContain("Trusted");
  });

  it("remove undoes a denial and the row goes", async () => {
    const d = desk([DENIED, TRUSTED]);
    await mount(d);
    await act(async () => {
      fireEvent.click(
        screen.getByRole("button", { name: "Remove decision for /w/secret" }),
      );
    });
    expect(d.revoked("hylla_trust_revoke")).toEqual(["/w/secret"]);
    expect(
      screen
        .getAllByTestId("trusted-folder-row")
        .map((r) => r.getAttribute("data-path")),
    ).toEqual(["/w/repo"]);
  });

  it("says what happens when there is nothing to list", async () => {
    await mount(desk([]));
    expect(screen.getByTestId("trusted-folders-empty").textContent).toBe(
      "No decisions yet. Hylla asks when an agent needs a folder.",
    );
  });

  it("a failed remove is an alert, and the row stays", async () => {
    await mount(
      desk([DENIED], [], { hylla_trust_revoke: "settings.db locked" }),
    );
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: /Remove decision/ }));
    });
    const alert = screen.getByTestId("trusted-folders-error");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.textContent).toContain("settings.db locked");
    expect(screen.getAllByTestId("trusted-folder-row")).toHaveLength(1);
  });

  const PAPER: FileTrustRow = {
    path: "/w/papers/paper.pdf",
    decision: "trusted",
    decided_at: 1_790_000_000,
  };
  const SCAN: FileTrustRow = {
    path: "/w/inbox/scan.pdf",
    decision: "denied",
    decided_at: 1_790_000_000,
  };

  it("lists each file decision apart from the folders, in plain words", async () => {
    await mount(desk([TRUSTED], [SCAN, PAPER]));
    expect(screen.getAllByTestId("trusted-folder-row")).toHaveLength(1);
    const rows = screen.getAllByTestId("trusted-file-row");
    expect(
      rows.map((r) => [
        r.getAttribute("data-path"),
        r.getAttribute("data-decision"),
      ]),
    ).toEqual([
      ["/w/inbox/scan.pdf", "denied"],
      ["/w/papers/paper.pdf", "trusted"],
    ]);
    expect(rows[0].textContent).toContain(
      "Not trusted: Hylla does not open it",
    );
    expect(rows[1].textContent).toContain("Trusted: Hylla opens it");
  });

  it("remove undoes a file decision, and only that one", async () => {
    const d = desk([TRUSTED], [SCAN, PAPER]);
    await mount(d);
    await act(async () => {
      fireEvent.click(
        screen.getByRole("button", {
          name: "Remove decision for /w/inbox/scan.pdf",
        }),
      );
    });
    expect(d.revoked("hylla_file_trust_revoke")).toEqual(["/w/inbox/scan.pdf"]);
    expect(d.revoked("hylla_trust_revoke")).toEqual([]);
    expect(
      screen
        .getAllByTestId("trusted-file-row")
        .map((r) => r.getAttribute("data-path")),
    ).toEqual(["/w/papers/paper.pdf"]);
    expect(screen.getAllByTestId("trusted-folder-row")).toHaveLength(1);
  });

  it("says when no file has been asked about, and alerts when the list cannot load", async () => {
    await mount(desk([]));
    expect(screen.getByTestId("trusted-files-empty").textContent).toBe(
      "No decisions yet. Hylla asks the first time you open a file.",
    );
    cleanup();
    await mount(desk([], [], { hylla_file_trust_list: "unreadable" }));
    expect(
      screen.getByTestId("trusted-files-load-error").getAttribute("role"),
    ).toBe("alert");
    expect(screen.queryByTestId("trusted-files-empty")).toBeNull();
  });

  it("a failed load is an alert, never an empty list", async () => {
    await mount(desk([], [], { hylla_trust_list: "unreadable" }));
    expect(
      screen.getByTestId("trusted-folders-load-error").getAttribute("role"),
    ).toBe("alert");
    expect(screen.queryByTestId("trusted-folders-empty")).toBeNull();
  });
});
