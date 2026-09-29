// @vitest-environment jsdom

import type { TrustedPath } from "@/lib/hylla";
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

function clientWith(start: TrustedPath[]) {
  const rows = { current: start };
  return {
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
