// @vitest-environment jsdom

import type { FileTrustRow, TrustedPath } from "@/lib/hylla";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TrustedFoldersSection } from "./TrustedFoldersSection";

afterEach(cleanup);

function clientWith(start: TrustedPath[], startFiles: FileTrustRow[] = []) {
  const rows = { current: start };
  const files = { current: startFiles };
  return {
    fileTrustList: vi.fn(async () => files.current),
    fileTrustRevoke: vi.fn(async (path: string) => {
      const before = files.current.length;
      files.current = files.current.filter((r) => r.path !== path);
      return files.current.length < before;
    }),
    trustList: vi.fn(async () => ({ items: rows.current, truncated: false })),
    trustRevoke: vi.fn(async (path: string) => {
      const before = rows.current.length;
      rows.current = rows.current.filter((r) => r.path !== path);
      return rows.current.length < before;
    }),
  };
}

async function mount(client: ReturnType<typeof clientWith>) {
  await act(async () => {
    render(<TrustedFoldersSection client={client} />);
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
    await mount(clientWith([DENIED, TRUSTED]));
    const rows = screen.getAllByTestId("trusted-folder-row");
    expect(rows.map((r) => r.getAttribute("data-path"))).toEqual([
      "/w/secret",
      "/w/repo",
    ]);
    expect(rows[0].textContent).toContain("Not trusted");
    expect(rows[1].textContent).toContain("Trusted");
  });

  it("remove undoes a denial and the row goes", async () => {
    const client = clientWith([DENIED, TRUSTED]);
    await mount(client);
    await act(async () => {
      fireEvent.click(
        screen.getByRole("button", { name: "Remove decision for /w/secret" }),
      );
    });
    expect(client.trustRevoke).toHaveBeenCalledWith("/w/secret");
    expect(
      screen
        .getAllByTestId("trusted-folder-row")
        .map((r) => r.getAttribute("data-path")),
    ).toEqual(["/w/repo"]);
  });

  it("says what happens when there is nothing to list", async () => {
    await mount(clientWith([]));
    expect(screen.getByTestId("trusted-folders-empty").textContent).toBe(
      "No decisions yet. Hylla asks when an agent needs a folder.",
    );
  });

  it("a failed remove is an alert, and the row stays", async () => {
    const client = clientWith([DENIED]);
    client.trustRevoke.mockRejectedValueOnce(new Error("settings.db locked"));
    await mount(client);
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
    await mount(clientWith([TRUSTED], [SCAN, PAPER]));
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
    const client = clientWith([TRUSTED], [SCAN, PAPER]);
    await mount(client);
    await act(async () => {
      fireEvent.click(
        screen.getByRole("button", {
          name: "Remove decision for /w/inbox/scan.pdf",
        }),
      );
    });
    expect(client.fileTrustRevoke.mock.calls).toEqual([["/w/inbox/scan.pdf"]]);
    expect(client.trustRevoke).not.toHaveBeenCalled();
    expect(
      screen
        .getAllByTestId("trusted-file-row")
        .map((r) => r.getAttribute("data-path")),
    ).toEqual(["/w/papers/paper.pdf"]);
    expect(screen.getAllByTestId("trusted-folder-row")).toHaveLength(1);
  });

  it("says when no file has been asked about, and alerts when the list cannot load", async () => {
    await mount(clientWith([]));
    expect(screen.getByTestId("trusted-files-empty").textContent).toBe(
      "No decisions yet. Hylla asks the first time you open a file.",
    );
    cleanup();
    const client = clientWith([]);
    client.fileTrustList.mockRejectedValueOnce(new Error("unreadable"));
    await mount(client);
    expect(
      screen.getByTestId("trusted-files-load-error").getAttribute("role"),
    ).toBe("alert");
    expect(screen.queryByTestId("trusted-files-empty")).toBeNull();
  });

  it("a failed load is an alert, never an empty list", async () => {
    const client = clientWith([]);
    client.trustList.mockRejectedValueOnce(new Error("unreadable"));
    await mount(client);
    expect(
      screen.getByTestId("trusted-folders-load-error").getAttribute("role"),
    ).toBe("alert");
    expect(screen.queryByTestId("trusted-folders-empty")).toBeNull();
  });
});
