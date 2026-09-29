// @vitest-environment jsdom

import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

const tauri = vi.hoisted(() => {
  const handlers = new Map<string, (e: { payload: unknown }) => void>();
  return {
    handlers,
    listen: vi.fn(
      async (name: string, h: (e: { payload: unknown }) => void) => {
        handlers.set(name, h);
        return () => handlers.delete(name);
      },
    ),
  };
});
vi.mock("@tauri-apps/api/event", () => ({ listen: tauri.listen }));

const sent = vi.hoisted(() => ({ sendNotice: vi.fn(async () => null) }));
vi.mock("@/modules/notices/send", () => sent);

vi.mock("@/modules/agents/lib/useWindowFocus", () => ({
  useWindowFocus: () => false,
}));
vi.mock("../lib/useWindowFocus", () => ({ useWindowFocus: () => false }));
vi.mock("../lib/review", () => ({ maybeTriggerManagedReview: vi.fn() }));
vi.mock("../components/AgentToast", () => ({ showAgentToast: vi.fn() }));
vi.mock("../lib/notify", () => ({ osNotify: vi.fn() }));
vi.mock("@/modules/terminal", () => ({
  hasLeaf: () => true,
  leafIdForPty: () => 5,
  ptyIdForLeaf: () => 1,
}));

import { PRIVATE_TITLE } from "@/modules/notices/text";
import { usePreferencesStore } from "@/modules/settings/preferences";
import type { Tab } from "@/modules/tabs";
import { osNotify } from "../lib/notify";
import { useAgentStore } from "../store/agentStore";
import { AgentNotificationsBridge } from "./AgentNotificationsBridge";

afterEach(() => {
  cleanup();
  tauri.handlers.clear();
  sent.sendNotice.mockClear();
  vi.mocked(osNotify).mockClear();
  useAgentStore.setState({ sessions: {}, notifications: [] });
});

function tabs(extra: Record<string, unknown> = {}): Tab[] {
  return [
    {
      id: 2,
      kind: "terminal",
      title: "api",
      paneTree: { kind: "leaf", id: 5 },
      activeLeafId: 5,
      ...extra,
    },
  ] as unknown as Tab[];
}

async function started(
  t: Tab[],
): Promise<(payload: Record<string, unknown>) => void> {
  render(
    <AgentNotificationsBridge tabs={t} activeId={9} onActivate={vi.fn()} />,
  );
  await vi.waitFor(() =>
    expect(tauri.handlers.has("hylla:agent-signal")).toBe(true),
  );
  const handler = tauri.handlers.get("hylla:agent-signal");
  const signal = (payload: Record<string, unknown>) => handler?.({ payload });
  signal({ id: 1, kind: "started", agent: "codex" });
  return signal;
}

describe("terminal attention as a notice", () => {
  it("a burst of attention marks for one waiting terminal is one notice, not one per mark", async () => {
    const signal = await started(tabs());

    // What `printf` of the hook's mark five times in a row produced in the
    // real lane app: five macOS notices and five phone pushes in 5 ms.
    for (let i = 0; i < 5; i++) signal({ id: 1, kind: "attention" });

    expect(sent.sendNotice).toHaveBeenCalledTimes(1);
  });

  it("asks again only after the terminal's state changes", async () => {
    const signal = await started(tabs());

    signal({ id: 1, kind: "attention" });
    signal({ id: 1, kind: "working" });
    signal({ id: 1, kind: "attention" });
    signal({ id: 1, kind: "attention" });
    signal({ id: 1, kind: "finished" });
    signal({ id: 1, kind: "attention" });

    expect(sent.sendNotice).toHaveBeenCalledTimes(3);
  });

  it("in a private tab carries the fixed words and is marked private", async () => {
    const signal = await started(tabs({ private: true, title: "private" }));

    signal({ id: 1, kind: "attention" });

    const [request] = sent.sendNotice.mock.calls[0] as unknown as [
      Record<string, unknown>,
    ];
    expect(request).toMatchObject({
      kind: "attention",
      title: PRIVATE_TITLE.attention,
      body: "",
      private: true,
    });
  });
});

describe("the existing 'Coding agent notifications' switch", () => {
  afterEach(() => usePreferencesStore.setState({ agentNotifications: true }));

  // Someone who turned agent alerts off before Notices existed did not ask
  // for a terminal's wait to reach the desktop or the phone.
  it("turned off still silences a terminal waiting for the person", async () => {
    usePreferencesStore.setState({ agentNotifications: false });
    const signal = await started(tabs());

    signal({ id: 1, kind: "attention" });
    signal({ id: 1, kind: "finished" });

    expect(sent.sendNotice).not.toHaveBeenCalled();
    expect(osNotify).not.toHaveBeenCalled();
  });
});

describe("an agent's finished turn as a system banner", () => {
  it("names the agent and the tab, except for a private tab, and opens its terminal", async () => {
    let signal = await started(tabs());
    signal({ id: 1, kind: "finished" });
    const target = { kind: "terminal", tabId: 2, leafId: 5, session: 1 };
    expect(osNotify).toHaveBeenLastCalledWith("Codex finished", "api", target);
    cleanup();
    useAgentStore.setState({ sessions: {}, notifications: [] });

    signal = await started(tabs({ private: true, title: "prod-db" }));
    signal({ id: 1, kind: "finished" });
    expect(osNotify).toHaveBeenLastCalledWith(
      PRIVATE_TITLE.agent_finished,
      "",
      target,
    );
    expect(JSON.stringify(vi.mocked(osNotify).mock.lastCall)).not.toMatch(
      /Codex|prod-db/,
    );
  });
});
