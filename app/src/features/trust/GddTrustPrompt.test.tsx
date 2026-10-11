// @vitest-environment jsdom

import { type Answer, desktop } from "@/features/kanban/desktop.test-support";
import type { HyllaClient, TrustRequest } from "@/lib/hylla";
import { clearMocks } from "@tauri-apps/api/mocks";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { GddTrustPrompt } from "./GddTrustPrompt";
import { useTrustStore } from "./store";

afterEach(() => {
  cleanup();
  clearMocks();
});
beforeEach(() => useTrustStore.getState().reset());

/**
 * Hylla's own client on a desktop holding `pending` trust requests, which an
 * answer clears as `hylla_trust_request_clear` does.
 */
function desktopWith(
  pending: TrustRequest[],
  more: Record<string, Answer> = {},
) {
  let requests = pending;
  return desktop({
    hylla_trust_requests: () => requests,
    hylla_trust_set: () => null,
    hylla_trust_request_clear: ({ path }) => {
      requests = requests.filter((r) => r.path !== path);
      return true;
    },
    ...more,
  });
}

async function mount(client: HyllaClient) {
  await act(async () => {
    render(<GddTrustPrompt client={client} pollMs={60_000} />);
  });
}

describe("GddTrustPrompt", () => {
  it("asks about a refused folder with its path, in plain words", async () => {
    const { client } = desktopWith([{ path: "/w/repo", kind: "repo" }]);
    await mount(client);
    const dialog = screen.getByRole("dialog");
    expect(dialog.textContent).toContain("Trust this folder?");
    expect(dialog.textContent).toContain("An agent wants to edit files here.");
    expect(screen.getByTestId("trust-path").textContent).toBe("/w/repo");
    expect(screen.getByTestId("trust-kind").textContent).toBe("repo");
  });

  it("trust folder saves the decision and closes", async () => {
    const d = desktopWith([{ path: "/w/repo", kind: "repo" }]);
    await mount(d.client);
    await act(async () => {
      fireEvent.click(screen.getByTestId("trust-folder"));
    });
    expect(d.calls("hylla_trust_set")).toEqual([
      { path: "/w/repo", kind: "repo", decision: "trusted" },
    ]);
    expect(d.calls("hylla_trust_request_clear")).toEqual([{ path: "/w/repo" }]);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("not now saves nothing", async () => {
    const d = desktopWith([{ path: "/w/repo", kind: "repo" }]);
    await mount(d.client);
    await act(async () => {
      fireEvent.click(screen.getByTestId("trust-later"));
    });
    expect(d.calls("hylla_trust_set")).toEqual([]);
    expect(d.calls("hylla_trust_request_clear")).toEqual([{ path: "/w/repo" }]);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("shows nothing when no request waits", async () => {
    const { client } = desktopWith([]);
    await mount(client);
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("says so when the requests cannot be read", async () => {
    const { client } = desktopWith([], {
      hylla_trust_requests: () => {
        throw "settings.db unreadable";
      },
    });
    await mount(client);
    const alert = screen.getByTestId("trust-prompt-error");
    expect(alert.getAttribute("role")).toBe("alert");
    expect(alert.textContent).toContain("settings.db unreadable");
  });
});
