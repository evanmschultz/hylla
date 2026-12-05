import { lookingAt } from "@/modules/notices/looking";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import type { Tab } from "@/modules/tabs";
import { hasLeaf, leafIdForPty, subscribeAnyPtyId } from "@/modules/terminal";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef } from "react";
import { displayAgent } from "../lib/format";
import { routeAgentNotification } from "../lib/route";
import type { AgentSession, AgentSignal, AgentState } from "../lib/types";
import { useWindowFocus } from "../lib/useWindowFocus";
import { useAgentStore } from "../store/agentStore";

type Activate = (tabId: number, leafId: number) => void;
type Ctx = {
  tabs: Tab[];
  activeId: number;
  activeSpaceId: string;
  focused: boolean;
  onActivate: Activate;
};

function tabInfo(
  tabs: Tab[],
  leafId: number,
): { tabId: number; title: string; private: boolean } | null {
  for (const t of tabs) {
    if (t.kind === "terminal" && hasLeaf(t.paneTree, leafId)) {
      return { tabId: t.id, title: t.title, private: t.private === true };
    }
  }
  return null;
}

function route(
  session: AgentSession,
  kind: "attention" | "finished",
  ctx: Ctx,
  idle = false,
  bellOnly = false,
): void {
  const info = tabInfo(ctx.tabs, session.leafId);
  const name = displayAgent(session.agent);
  const heading =
    kind === "attention" ? `${name} needs your input` : `${name} finished`;

  routeAgentNotification({
    source: "terminal",
    agent: session.agent,
    kind,
    title: heading,
    body: info?.title,
    focused: ctx.focused,
    visible: lookingAt(ctx, session.tabId, session.leafId),
    // Stop fires every turn, so a finished turn never toasts; a wait does.
    allowToast: kind === "attention",
    tabId: session.tabId,
    leafId: session.leafId,
    private: info?.private ?? false,
    idle,
    bellOnly,
    onActivate: () => ctx.onActivate(session.tabId, session.leafId),
  });
}

/**
 * Where one terminal's agent stands, or null while none runs there.
 * `replayed`: rebuilt from the terminal's replay, not heard live.
 */
type Standing = {
  agent: string;
  state: AgentState;
  idle: boolean;
  replayed: boolean;
} | null;

function standingAfter(
  before: Standing | undefined,
  sig: AgentSignal,
): Standing | undefined {
  if (sig.kind === "now") {
    return sig.agent !== null && sig.state !== null
      ? {
          agent: sig.agent,
          state: sig.state,
          idle: sig.idle,
          replayed: sig.replayed === true,
        }
      : null;
  }
  switch (sig.kind) {
    case "started":
      return {
        agent: sig.agent ?? "agent",
        state: "working",
        idle: false,
        replayed: false,
      };
    case "exited":
      return null;
    default:
      // A change to an agent never heard start says nothing of which agent.
      return before
        ? { ...before, state: sig.kind, idle: sig.idle, replayed: false }
        : before;
  }
}

/**
 * Says a terminal waits for the person, from the desktop only. The desktop
 * owns the shells and the Notices choices, and a phone hears by push: a
 * notice the phone sent too would reach the person twice, about a tab the
 * desktop does not have. The phone shows the wait on its Terminals item.
 * A wait rebuilt from a replay is only a bell row: the app's earlier run may
 * already have told it.
 */
function tellWait(
  session: AgentSession,
  ctx: Ctx,
  idle: boolean,
  replayed = false,
): void {
  if (isPhoneBuild()) return;
  route(session, "attention", ctx, idle, replayed);
}

/**
 * Brings `leafId`'s agent to where it stands, from however far behind: a
 * wait is told once, as a live one is, and a turn that ended while nobody
 * listened is shown without being told again. A replayed wait is one bell
 * row and stays unclaimed: the agent's first live ask for it is told.
 */
function catchUp(leafId: number, now: Standing, ctx: Ctx): void {
  const store = useAgentStore.getState();
  const had = store.sessions[leafId];
  if (now === null) {
    if (!had) return;
    store.finish(leafId);
    return;
  }
  if (!had || had.agent !== now.agent) {
    const info = tabInfo(ctx.tabs, leafId);
    if (!info) return;
    store.start(leafId, info.tabId, now.agent);
  }
  if (now.state === "working") {
    store.setStatus(leafId, "working");
    return;
  }
  store.setStatus(leafId, "waiting");
  if (now.state !== "attention") return;
  const claimed = now.replayed
    ? store.claimReplayedBell(leafId)
    : store.claimAttention(leafId);
  if (!claimed) return;
  const session = useAgentStore.getState().sessions[leafId];
  if (session) tellWait(session, ctx, now.idle, now.replayed);
}

/**
 * The pane showing desktop terminal `pty`: the one bound to it, else that of
 * a tab mirroring it whose pane has not been drawn yet, as a tab restored
 * after a relaunch is until it is shown.
 */
function leafFor(pty: number, tabs: Tab[]): number | null {
  const bound = leafIdForPty(pty);
  if (bound !== null) return bound;
  for (const t of tabs) {
    if (t.kind === "terminal" && t.remote?.sessionId === pty) {
      return t.activeLeafId;
    }
  }
  return null;
}

/** Every pane that shows a terminal the desktop has spoken of, caught up. */
function catchUpAll(standing: Map<number, Standing>, ctx: Ctx): void {
  for (const [pty, now] of standing) {
    const leafId = leafFor(pty, ctx.tabs);
    if (leafId !== null) catchUp(leafId, now, ctx);
  }
}

function handleSignal(
  sig: AgentSignal,
  ctx: Ctx,
  standing: Map<number, Standing>,
): void {
  const now = standingAfter(standing.get(sig.id), sig);
  if (now !== undefined) standing.set(sig.id, now);
  const leafId = leafFor(sig.id, ctx.tabs);
  if (leafId === null) return;
  const store = useAgentStore.getState();
  // A page that missed the start, or every signal, takes up where the agent
  // stands instead of dropping what follows.
  if (
    sig.kind === "now" ||
    (sig.kind !== "started" && sig.kind !== "exited" && !store.sessions[leafId])
  ) {
    if (now !== undefined) catchUp(leafId, now, ctx);
    return;
  }

  switch (sig.kind) {
    case "started": {
      const info = tabInfo(ctx.tabs, leafId);
      if (!info) return;
      store.start(leafId, info.tabId, sig.agent ?? "agent");
      return;
    }
    case "working":
      store.setStatus(leafId, "working");
      return;
    case "attention": {
      store.setStatus(leafId, "waiting");
      // A hook can mark the same wait many times; the person hears it once.
      // A wait they answered is reported as `working` before the next ask.
      if (!store.claimAttention(leafId)) return;
      const session = useAgentStore.getState().sessions[leafId];
      if (session) tellWait(session, ctx, sig.idle);
      return;
    }
    case "finished": {
      store.releaseAttention(leafId);
      store.setStatus(leafId, "waiting");
      if (isPhoneBuild()) return;
      const session = store.sessions[leafId];
      if (session) route(session, "finished", ctx);
      return;
    }
    case "exited":
      store.finish(leafId);
      return;
  }
}

export function AgentNotificationsBridge({
  tabs,
  activeId,
  activeSpaceId,
  onActivate,
}: {
  tabs: Tab[];
  activeId: number;
  activeSpaceId: string;
  onActivate: Activate;
}) {
  const focused = useWindowFocus();
  const ctxRef = useRef<Ctx>({
    tabs,
    activeId,
    activeSpaceId,
    focused,
    onActivate,
  });
  ctxRef.current = { tabs, activeId, activeSpaceId, focused, onActivate };

  // By the desktop's terminal id: a signal for a terminal no pane here
  // shows yet is kept, and the pane takes it up once there is one.
  const standingRef = useRef(new Map<number, Standing>());

  useEffect(() => {
    let alive = true;
    let unlisten: (() => void) | undefined;
    const standing = standingRef.current;
    listen<AgentSignal>("hylla:agent-signal", (e) =>
      handleSignal(e.payload, ctxRef.current, standing),
    )
      .then(async (u) => {
        if (!alive) {
          u();
          return;
        }
        unlisten = u;
        // Asked only once listening, so no change falls between the answer
        // and the signals: a standing the desktop emitted before this page
        // listened, or before it reloaded, is not lost.
        const standings = await invoke<AgentSignal[]>("pty_agent_standings");
        if (!alive || !Array.isArray(standings)) return;
        for (const sig of standings) {
          handleSignal(sig, ctxRef.current, standing);
        }
      })
      .catch(() => {});
    const unbound = subscribeAnyPtyId(() =>
      catchUpAll(standing, ctxRef.current),
    );
    return () => {
      alive = false;
      unlisten?.();
      unbound();
    };
  }, []);

  // Tabs restored after a relaunch arrive after the desktop has spoken.
  useEffect(() => {
    catchUpAll(standingRef.current, { ...ctxRef.current, tabs });
  }, [tabs]);

  return null;
}
