// @vitest-environment jsdom

import type { HyllaClient, TrustRequest } from "@/lib/hylla";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { GddTrustPrompt } from "./GddTrustPrompt";
import { useTrustStore } from "./store";

afterEach(cleanup);
beforeEach(() => useTrustStore.getState().reset());

function clientWith(pending: TrustRequest[]) {
  const requests = { current: pending };
  const client = {
    trustRequests: vi.fn(async () => requests.current),
    trustSet: vi.fn(async () => undefined),
    trustRequestClear: vi.fn(async (path: string) => {
      requests.current = requests.current.filter((r) => r.path !== path);
      return true;
    }),
  } as unknown as HyllaClient;
  return { client, requests };
}

async function mount(client: HyllaClient) {
  await act(async () => {
    render(<GddTrustPrompt client={client} pollMs={60_000} />);
  });
}

describe("GddTrustPrompt", () => {
  it("asks about a refused folder with its path, in plain words", async () => {
    const { client } = clientWith([{ path: "/w/repo", kind: "repo" }]);
    await mount(client);
    const dialog = screen.getByRole("dialog");
    expect(dialog.textContent).toContain("Trust this folder?");
    expect(dialog.textContent).toContain("An agent wants to edit files here.");
    expect(screen.getByTestId("trust-path").textContent).toBe("/w/repo");
    expect(screen.getByTestId("trust-kind").textContent).toBe("repo");
  });

  it("trust folder saves the decision and closes", async () => {
    const { client } = clientWith([{ path: "/w/repo", kind: "repo" }]);
    await mount(client);
    await act(async () => {
      fireEvent.click(screen.getByTestId("trust-folder"));
    });
    expect(client.trustSet).toHaveBeenCalledWith("/w/repo", "repo", "trusted");
    expect(client.trustRequestClear).toHaveBeenCalledWith("/w/repo");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("not now saves nothing", async () => {
    const { client } = clientWith([{ path: "/w/repo", kind: "repo" }]);
    await mount(client);
    await act(async () => {
      fireEvent.click(screen.getByTestId("trust-later"));
    });
    expect(client.trustSet).not.toHaveBeenCalled();
    expect(client.trustRequestClear).toHaveBeenCalledWith("/w/repo");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("shows nothing when no request waits", async () => {
    const { client } = clientWith([]);
    await mount(client);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("says so when the requests cannot be read", async () => {
    const client = {
      trustRequests: vi.fn(async () => {
        throw new Error("settings.db unreadable");
      }),
    } as unknown as HyllaClient;
    await mount(client);
    const alert = screen.getByTestId("trust-prompt-error");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.textContent).toContain("settings.db unreadable");
  });
});
