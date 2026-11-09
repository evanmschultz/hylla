// @vitest-environment jsdom

import { clearDesktop } from "@/features/pairing/desktop.test-support";
import { type Agent, BUILTIN_AGENTS } from "@/modules/ai/lib/agents";
import type { Snippet } from "@/modules/ai/lib/snippets";
import { useAgentsStore } from "@/modules/ai/store/agentsStore";
import { useSnippetsStore } from "@/modules/ai/store/snippetsStore";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AgentsSection } from "./AgentsSection";
import { type Disk, settingsHost } from "./settingsHost.test-support";

// The section, both stores and the app store run for real; only the desktop
// answers, through Tauri's own IPC mock. Installed before any module loads:
// some ask the desktop as they import.
await vi.hoisted(async () => {
  const mocks = await import("@tauri-apps/api/mocks");
  mocks.mockWindows("main");
  mocks.mockIPC(() => null);
});

const MINE: Agent = {
  id: "a-mine",
  name: "Test Engineer",
  description: "",
  instructions: "Write the test first.",
  icon: "spark",
  builtIn: false,
};

const SNIP: Snippet = {
  id: "sn-1",
  handle: "review",
  name: "Review list",
  description: "",
  content: "Check the edges.",
};

const LOCKED = "settings.db could not be read: database is locked";

/** Whether the desktop refuses to read each store. */
let failing: { agents: boolean; snippets: boolean };
let host: ReturnType<typeof settingsHost>;

beforeEach(() => {
  failing = { agents: true, snippets: true };
  const disk: Disk = {
    desktop: { customAgents: [MINE], snippets: [SNIP] },
    files: {},
  };
  host = settingsHost(
    {
      hylla_app_store_entries: ({ store }) => {
        if (store === "ai-agents" && failing.agents) throw LOCKED;
        return Object.entries(disk.desktop);
      },
      hylla_app_store_get: ({ store, key }) => {
        if (store === "ai-snippets" && failing.snippets) throw LOCKED;
        return disk.desktop[key as string] ?? null;
      },
    },
    disk,
  );
  // Each spec starts as a new window does: nothing loaded yet.
  useAgentsStore.setState({
    hydrated: false,
    error: null,
    customAgents: [],
    activeId: BUILTIN_AGENTS[0].id,
  });
  useSnippetsStore.setState({ hydrated: false, error: null, snippets: [] });
});

afterEach(async () => {
  cleanup();
  await clearDesktop();
});

/** Lets the stores' reads settle. */
async function settle(): Promise<void> {
  await act(async () => {
    await new Promise((r) => setTimeout(r, 0));
  });
}

async function mount(): Promise<void> {
  await act(async () => {
    render(<AgentsSection />);
  });
  await settle();
}

function button(name: string | RegExp): HTMLButtonElement {
  return screen.getByRole("button", { name }) as HTMLButtonElement;
}

describe("AgentsSection when its lists do not load", () => {
  it("says so in an alert and turns every edit off", async () => {
    await mount();

    for (const id of ["agents-load-error", "snippets-load-error"]) {
      const alert = screen.getByTestId(id);
      expect(alert.getAttribute("role")).toBe("alert");
      expect(alert.textContent).toContain("database is locked");
      expect(alert.textContent).toContain("Editing is off until they load.");
    }
    expect(button("New agent").disabled).toBe(true);
    expect(button("New snippet").disabled).toBe(true);
    for (const use of screen.getAllByRole("button", { name: "Use agent" })) {
      expect((use as HTMLButtonElement).disabled).toBe(true);
    }
    // A list that did not load is never shown as empty.
    expect(screen.queryByTestId("snippets-empty")).toBeNull();
    expect(host.desktop.calls("hylla_app_store_set")).toEqual([]);
    expect(host.desktop.refused()).toEqual([]);
  });

  it("Try again with a good load clears the alert and turns edits on", async () => {
    await mount();
    failing = { agents: false, snippets: false };

    const retryAgents = screen.getByTestId("agents-load-error-retry");
    retryAgents.focus();
    expect(document.activeElement).toBe(retryAgents);
    await act(async () => {
      fireEvent.click(retryAgents);
    });
    await act(async () => {
      fireEvent.click(screen.getByTestId("snippets-load-error-retry"));
    });
    await settle();

    expect(screen.queryByTestId("agents-load-error")).toBeNull();
    expect(screen.queryByTestId("snippets-load-error")).toBeNull();
    expect(button("New agent").disabled).toBe(false);
    expect(button("New snippet").disabled).toBe(false);
    expect(button("Edit agent Test Engineer").disabled).toBe(false);
    expect(button("Delete agent Test Engineer").disabled).toBe(false);
    expect(button("Edit snippet Review list").disabled).toBe(false);
    expect(button("Delete snippet Review list").disabled).toBe(false);
    expect(host.desktop.calls("hylla_app_store_set")).toEqual([]);
    expect(host.desktop.refused()).toEqual([]);
  });

  it("a reload that fails after a good load turns every item's edit off", async () => {
    failing = { agents: false, snippets: false };
    await mount();
    expect(button("Edit agent Test Engineer").disabled).toBe(false);
    expect(button("Edit snippet Review list").disabled).toBe(false);

    // The change listener is once per window, and an earlier spec in this
    // file already took it, so the state a failed reload leaves is set here;
    // the stores' own specs prove a failed reload leaves it.
    await act(async () => {
      useAgentsStore.setState({ hydrated: false, error: LOCKED });
      useSnippetsStore.setState({ hydrated: false, error: LOCKED });
    });

    // The lists stay on screen, but none of their items can be changed.
    for (const name of [
      "Edit agent Test Engineer",
      "Delete agent Test Engineer",
      "Edit snippet Review list",
      "Delete snippet Review list",
    ]) {
      expect(button(name).disabled).toBe(true);
    }
    expect(button("New agent").disabled).toBe(true);
    expect(button("New snippet").disabled).toBe(true);
    const alert = screen.getByTestId("agents-load-error");
    expect(alert.textContent).toContain("database is locked");
    expect(host.desktop.calls("hylla_app_store_set")).toEqual([]);
    expect(host.desktop.refused()).toEqual([]);
  });
});

const FULL = "settings.db could not be written: disk is full";

/** The alerts a person can reach now: one behind a modal dialog is hidden. */
function alertsSaying(text: string): HTMLElement[] {
  const alerts = screen.queryAllByRole("alert");
  return alerts.filter((a) => a.textContent?.includes(text));
}

describe("AgentsSection when a save fails", () => {
  it("a snippet save that fails says why and keeps the typed text", async () => {
    failing = { agents: false, snippets: false };
    await mount();
    host.desktop.answer("hylla_app_store_set", () => {
      throw FULL;
    });

    await act(async () => {
      fireEvent.click(button("Edit snippet Review list"));
    });
    const dialog = screen.getByRole("dialog");
    const content = within(dialog).getByLabelText("Content");
    await act(async () => {
      fireEvent.change(content, { target: { value: "Typed text kept." } });
    });
    // A rejection the page does not catch fails the whole vitest run.
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    await settle();

    const alerts = alertsSaying("disk is full");
    expect(alerts.length).toBeGreaterThan(0);
    expect(screen.getByRole("dialog")).toBe(dialog);
    const kept = within(dialog).getByLabelText("Content");
    expect((kept as HTMLTextAreaElement).value).toBe("Typed text kept.");
    expect(host.disk.desktop.snippets).toEqual([SNIP]);
  });

  it("an agent save that fails says why and keeps the typed text", async () => {
    failing = { agents: false, snippets: false };
    await mount();
    host.desktop.answer("hylla_app_store_set", () => {
      throw FULL;
    });

    await act(async () => {
      fireEvent.click(button("Edit agent Test Engineer"));
    });
    const dialog = screen.getByRole("dialog");
    const instructions = within(dialog).getByLabelText("Instructions");
    await act(async () => {
      fireEvent.change(instructions, {
        target: { value: "Typed text kept." },
      });
    });
    await act(async () => {
      fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    });
    await settle();

    const alerts = alertsSaying("disk is full");
    expect(alerts.length).toBeGreaterThan(0);
    expect(screen.getByRole("dialog")).toBe(dialog);
    const kept = within(dialog).getByLabelText("Instructions");
    expect((kept as HTMLTextAreaElement).value).toBe("Typed text kept.");
    expect(host.disk.desktop.customAgents).toEqual([MINE]);
  });
});
