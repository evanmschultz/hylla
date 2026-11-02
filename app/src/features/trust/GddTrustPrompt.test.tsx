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
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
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

  describe("when an answer cannot be saved", () => {
    const POLL_MS = 20_000;
    const CALL_DEADLINE_MS = 10_000;
    const REPO: TrustRequest = { path: "/w/repo", kind: "repo" };

    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    async function press(id: string) {
      await act(async () => {
        fireEvent.click(screen.getByTestId(id));
      });
    }

    it("a save with no answer in time says it may not have saved, plainly", async () => {
      const { client } = desktopWith([REPO], {
        hylla_trust_set: () => new Promise(() => {}),
      });
      await act(async () => {
        render(<GddTrustPrompt client={client} pollMs={POLL_MS} />);
      });
      await press("trust-folder");
      await act(() => vi.advanceTimersByTimeAsync(CALL_DEADLINE_MS));
      const said = screen.getByTestId("trust-persist-error");
      expect(said.getAttribute("role")).toBe("alert");
      expect(said.getAttribute("data-tone")).toBe("error");
      expect(said.textContent).toContain("may not have been saved");
      expect(said.textContent).toContain("Try again");
      expect(said.textContent).toContain("Settings > Trusted folders");
      for (const raw of ["Can't check", "timed out", "hylla_trust"]) {
        expect(said.textContent).not.toContain(raw);
      }
      expect(said.textContent).not.toMatch(/\d\s*ms/);
      expect(screen.queryByTestId("trust-prompt-error")).toBeNull();
    });

    it("a refused save keeps its own words, under a save title", async () => {
      const { client } = desktopWith([REPO], {
        hylla_trust_set: () => {
          throw "settings.db is read only";
        },
      });
      await act(async () => {
        render(<GddTrustPrompt client={client} pollMs={POLL_MS} />);
      });
      await press("trust-folder");
      const said = screen.getByTestId("trust-persist-error");
      expect(said.getAttribute("role")).toBe("alert");
      expect(said.getAttribute("data-tone")).toBe("error");
      expect(said.className).toContain("destructive");
      expect(said.textContent).toContain("Couldn't save your answer");
      expect(said.textContent).toContain("settings.db is read only");
      expect(said.textContent).not.toContain("Can't check");
    });

    it("a refusal whose words say timed out still reads as a refusal", async () => {
      const { client } = desktopWith([REPO], {
        hylla_trust_set: () => {
          throw "the settings store timed out after 5s";
        },
      });
      await act(async () => {
        render(<GddTrustPrompt client={client} pollMs={POLL_MS} />);
      });
      await press("trust-folder");
      const said = screen.getByTestId("trust-persist-error");
      expect(said.textContent).toContain("Couldn't save your answer");
      expect(said.textContent).toContain("timed out after 5s");
      expect(said.textContent).not.toContain("may not have been saved");
    });

    it("stays in the open dialog, with no toast, and it can answer again", async () => {
      const d = desktopWith([REPO], {
        hylla_trust_set: () => {
          throw "settings.db is read only";
        },
      });
      await act(async () => {
        render(<GddTrustPrompt client={d.client} pollMs={POLL_MS} />);
      });
      await press("trust-folder");
      expect(screen.getByRole("dialog")).toBeTruthy();
      expect(screen.queryByTestId("trust-prompt-error")).toBeNull();
      expect(screen.queryByTestId("trust-prompt-slow")).toBeNull();
      expect(screen.getAllByRole("alert")).toHaveLength(1);
      const trust = screen.getByTestId("trust-folder") as HTMLButtonElement;
      expect(trust.disabled).toBe(false);
      await press("trust-folder");
      expect(d.calls("hylla_trust_set")).toHaveLength(2);
    });

    it("a good poll does not clear it, since a poll says nothing of the save", async () => {
      const { client } = desktopWith([REPO], {
        hylla_trust_set: () => {
          throw "settings.db is read only";
        },
      });
      await act(async () => {
        render(<GddTrustPrompt client={client} pollMs={POLL_MS} />);
      });
      await press("trust-folder");
      await act(() => vi.advanceTimersByTimeAsync(POLL_MS));
      expect(screen.getByTestId("trust-persist-error")).toBeTruthy();
    });

    it("the message goes while another try is on its way", async () => {
      let calls = 0;
      const { client } = desktopWith([REPO], {
        hylla_trust_set: () => {
          calls += 1;
          if (calls === 1) throw "settings.db is read only";
          return new Promise(() => {});
        },
      });
      await act(async () => {
        render(<GddTrustPrompt client={client} pollMs={POLL_MS} />);
      });
      await press("trust-folder");
      await press("trust-folder");
      expect(screen.queryByTestId("trust-persist-error")).toBeNull();
    });

    it("answers once however fast it is pressed, and locks while it saves", async () => {
      const d = desktopWith([REPO], {
        hylla_trust_set: () => new Promise(() => {}),
      });
      await act(async () => {
        render(<GddTrustPrompt client={d.client} pollMs={POLL_MS} />);
      });
      const trust = screen.getByTestId("trust-folder") as HTMLButtonElement;
      await act(async () => {
        // Both land before React applies `disabled`.
        fireEvent.click(trust);
        fireEvent.click(trust);
      });
      expect(d.calls("hylla_trust_set")).toHaveLength(1);
      for (const id of ["trust-folder", "trust-deny", "trust-later"]) {
        expect((screen.getByTestId(id) as HTMLButtonElement).disabled).toBe(
          true,
        );
      }
    });

    it("the next folder in line can be answered too", async () => {
      const d = desktopWith([REPO, { path: "/w/next", kind: "repo" }]);
      await act(async () => {
        render(<GddTrustPrompt client={d.client} pollMs={POLL_MS} />);
      });
      await press("trust-folder");
      expect(screen.getByTestId("trust-path").textContent).toBe("/w/next");
      await press("trust-folder");
      expect(d.calls("hylla_trust_set").map((c) => c.path)).toEqual([
        "/w/repo",
        "/w/next",
      ]);
      expect(screen.queryByRole("dialog")).toBeNull();
    });

    it("don't trust saves that decision", async () => {
      const d = desktopWith([REPO]);
      await act(async () => {
        render(<GddTrustPrompt client={d.client} pollMs={POLL_MS} />);
      });
      await press("trust-deny");
      expect(d.calls("hylla_trust_set")).toEqual([
        { path: "/w/repo", kind: "repo", decision: "denied" },
      ]);
      expect(screen.queryByRole("dialog")).toBeNull();
    });

    it("Escape means not now, never a decision, and offers no close button", async () => {
      const d = desktopWith([REPO]);
      await act(async () => {
        render(<GddTrustPrompt client={d.client} pollMs={POLL_MS} />);
      });
      const dialog = screen.getByRole("dialog");
      expect(screen.queryByRole("button", { name: "Close" })).toBeNull();
      await act(async () => {
        fireEvent.keyDown(dialog, { key: "Escape" });
      });
      expect(d.calls("hylla_trust_set")).toEqual([]);
      expect(d.calls("hylla_trust_request_clear")).toEqual([
        { path: "/w/repo" },
      ]);
      expect(screen.queryByRole("dialog")).toBeNull();
    });

    it("trying again clears it, and a good save closes everything", async () => {
      let refuse = true;
      const { client } = desktopWith([REPO], {
        hylla_trust_set: () => {
          if (refuse) throw "settings.db is read only";
          return null;
        },
      });
      await act(async () => {
        render(<GddTrustPrompt client={client} pollMs={POLL_MS} />);
      });
      await press("trust-folder");
      expect(screen.getByTestId("trust-persist-error")).toBeTruthy();
      refuse = false;
      await press("trust-folder");
      expect(screen.queryByTestId("trust-persist-error")).toBeNull();
      expect(screen.queryByRole("dialog")).toBeNull();
    });

    it("goes with its folder when another answer takes the request away", async () => {
      let pending = [REPO];
      const { client } = desktopWith([], {
        hylla_trust_requests: () => pending,
        hylla_trust_set: () => {
          throw "settings.db is read only";
        },
      });
      await act(async () => {
        render(<GddTrustPrompt client={client} pollMs={POLL_MS} />);
      });
      await press("trust-folder");
      expect(screen.getByTestId("trust-persist-error")).toBeTruthy();
      pending = [];
      await act(() => vi.advanceTimersByTimeAsync(POLL_MS));
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(screen.queryByTestId("trust-persist-error")).toBeNull();
    });
  });

  describe("when a poll gets no answer in time", () => {
    const POLL_MS = 20_000;
    /** The transport's own deadline on a call, which a hung answer runs into. */
    const CALL_DEADLINE_MS = 10_000;

    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    /**
     * Hylla's client on a desktop whose first read of requests never answers,
     * so the real deadline ends it; each later poll takes the next answer.
     */
    async function slowDesktop(next: Answer) {
      let calls = 0;
      const { client } = desktopWith([], {
        hylla_trust_requests: (args) => {
          calls += 1;
          return calls === 1 ? new Promise(() => {}) : next(args);
        },
      });
      await act(async () => {
        render(<GddTrustPrompt client={client} pollMs={POLL_MS} />);
      });
      await act(() => vi.advanceTimersByTimeAsync(CALL_DEADLINE_MS));
    }

    const nextPoll = () =>
      act(() => vi.advanceTimersByTimeAsync(POLL_MS - CALL_DEADLINE_MS));

    it("says nothing while the first call is still inside its deadline", async () => {
      const { client } = desktopWith([], {
        hylla_trust_requests: () => new Promise(() => {}),
      });
      await act(async () => {
        render(<GddTrustPrompt client={client} pollMs={POLL_MS} />);
      });
      await act(() => vi.advanceTimersByTimeAsync(CALL_DEADLINE_MS - 1));
      expect(screen.queryByTestId("trust-prompt-slow")).toBeNull();
    });

    it("never stacks a poll on one that has not ended", async () => {
      const d = desktopWith([], {
        hylla_trust_requests: () => new Promise(() => {}),
      });
      await act(async () => {
        render(<GddTrustPrompt client={d.client} pollMs={1000} />);
      });
      await act(() => vi.advanceTimersByTimeAsync(CALL_DEADLINE_MS - 1));
      expect(d.calls("hylla_trust_requests")).toHaveLength(1);
    });

    it("stops polling when it unmounts, and drops a late answer", async () => {
      let answer: (rows: TrustRequest[]) => void = () => {};
      const d = desktopWith([], {
        hylla_trust_requests: () =>
          new Promise((resolve) => {
            answer = resolve;
          }),
      });
      let view!: ReturnType<typeof render>;
      await act(async () => {
        view = render(<GddTrustPrompt client={d.client} pollMs={1000} />);
      });
      view.unmount();
      await act(async () => {
        answer([{ path: "/w/repo", kind: "repo" }]);
        await vi.advanceTimersByTimeAsync(CALL_DEADLINE_MS * 2);
      });
      expect(d.calls("hylla_trust_requests")).toHaveLength(1);
      expect(useTrustStore.getState().queue).toEqual([]);
    });

    it("says the check is slow and will try again, not that trust failed", async () => {
      await slowDesktop(() => []);
      const note = screen.getByTestId("trust-prompt-slow");
      expect(note.getAttribute("role")).toBe("status");
      expect(note.getAttribute("data-tone")).toBeNull();
      expect(note.className).toContain("pointer-events-none");
      expect(note.className).not.toContain("destructive");
      expect(note.textContent).toContain("slow to answer");
      expect(note.textContent).toContain("keep trying");
      expect(note.textContent).toContain("Nothing is trusted");
      for (const raw of ["Can't check", "timed out", "hylla_trust"]) {
        expect(note.textContent).not.toContain(raw);
      }
      expect(note.textContent).not.toMatch(/\d\s*ms/);
      expect(screen.queryByTestId("trust-prompt-error")).toBeNull();
    });

    it("clears on the next good poll", async () => {
      await slowDesktop(() => []);
      await nextPoll();
      expect(screen.queryByTestId("trust-prompt-slow")).toBeNull();
      expect(screen.queryByRole("alert")).toBeNull();
    });

    it("still asks when a later poll finds a request", async () => {
      await slowDesktop(() => [{ path: "/w/repo", kind: "repo" }]);
      await nextPoll();
      expect(screen.queryByTestId("trust-prompt-slow")).toBeNull();
      expect(screen.getByRole("dialog").textContent).toContain(
        "Trust this folder?",
      );
    });

    it("keeps a refusal whose words say timed out as a refusal", async () => {
      const { client } = desktopWith([], {
        hylla_trust_requests: () => {
          throw "the settings store timed out after 5s";
        },
      });
      await act(async () => {
        render(<GddTrustPrompt client={client} pollMs={POLL_MS} />);
      });
      const alert = screen.getByTestId("trust-prompt-error");
      expect(alert.textContent).toContain("timed out after 5s");
      expect(screen.queryByTestId("trust-prompt-slow")).toBeNull();
    });

    it("keeps a standing refusal when a later poll runs out of time", async () => {
      let calls = 0;
      const { client } = desktopWith([], {
        hylla_trust_requests: () => {
          calls += 1;
          if (calls === 1) throw "settings.db unreadable";
          return new Promise(() => {});
        },
      });
      await act(async () => {
        render(<GddTrustPrompt client={client} pollMs={POLL_MS} />);
      });
      await act(() => vi.advanceTimersByTimeAsync(POLL_MS + CALL_DEADLINE_MS));
      expect(screen.getByTestId("trust-prompt-error").textContent).toContain(
        "settings.db unreadable",
      );
      expect(screen.queryByTestId("trust-prompt-slow")).toBeNull();
    });

    it("a refusal clears on the next good poll", async () => {
      let calls = 0;
      const { client } = desktopWith([], {
        hylla_trust_requests: () => {
          calls += 1;
          if (calls === 1) throw "settings.db unreadable";
          return [];
        },
      });
      await act(async () => {
        render(<GddTrustPrompt client={client} pollMs={POLL_MS} />);
      });
      expect(screen.getByTestId("trust-prompt-error")).toBeTruthy();
      await act(() => vi.advanceTimersByTimeAsync(POLL_MS));
      expect(screen.queryByRole("alert")).toBeNull();
    });

    it("gives way to a real refusal, in the refusal's own words", async () => {
      await slowDesktop(() => {
        throw "settings.db unreadable";
      });
      await nextPoll();
      expect(screen.queryByTestId("trust-prompt-slow")).toBeNull();
      const alert = screen.getByTestId("trust-prompt-error");
      expect(alert.getAttribute("data-tone")).toBe("error");
      expect(alert.textContent).toContain("Can't check folder trust");
      expect(alert.textContent).toContain("settings.db unreadable");
    });
  });
});
