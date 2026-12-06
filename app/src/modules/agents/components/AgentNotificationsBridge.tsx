import { lookingAt } from "@/modules/notices/looking";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import type { Tab } from "@/modules/tabs";
import { hasLeaf, leafIdForPty, subscribeAnyPtyId } from "@/modules/terminal";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useRef, useState } from "react";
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
  told: ToldWaits;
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
  onTold?: () => void,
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
    onTold,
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

const TOLD_KEY = "hylla:agent-waits-told";

/**
 * The desktop terminals whose current wait a page of this browsing session
 * told. Kept in `sessionStorage`, so a reload keeps it and a relaunch does
 * not; read once as a page mounts, and written only when it changes, since
 * every tool an agent runs is a live signal. A standing names no wait, so
 * each terminal's mark lasts until it is heard doing anything but wait.
 */
class ToldWaits {
  private readonly ids: Set<number>;
  /** How many waits of each terminal ended while this page listened. */
  private readonly ends = new Map<number, number>();

  constructor() {
    this.ids = ToldWaits.read();
  }

  private static read(): Set<number> {
    try {
      const raw = sessionStorage.getItem(TOLD_KEY);
      const ids: unknown = raw === null ? [] : JSON.parse(raw);
      return new Set(
        Array.isArray(ids) ? ids.filter((id) => typeof id === "number") : [],
      );
    } catch {
      return new Set();
    }
  }

  has(pty: number): boolean {
    return this.ids.has(pty);
  }

  /**
   * What marks `pty`'s wait told once something showed it: nothing, should
   * the wait have ended before then.
   */
  telling(pty: number): () => void {
    const ends = this.ends.get(pty) ?? 0;
    return () => {
      if ((this.ends.get(pty) ?? 0) === ends) this.set(pty, true);
    };
  }

  /** `pty`'s agent did anything but wait: its next wait is a new one. */
  ended(pty: number): void {
    this.ends.set(pty, (this.ends.get(pty) ?? 0) + 1);
    this.set(pty, false);
  }

  private set(pty: number, told: boolean): void {
    if (this.ids.has(pty) === told) return;
    if (told) this.ids.add(pty);
    else this.ids.delete(pty);
    try {
      if (this.ids.size === 0) sessionStorage.removeItem(TOLD_KEY);
      else sessionStorage.setItem(TOLD_KEY, JSON.stringify([...this.ids]));
    } catch {
      // Without storage a reload tells the wait once more, never misses it.
    }
  }
}

/**
 * Says a terminal waits for the person, from the desktop only. The desktop
 * owns the shells and the Notices choices, and a phone hears by push: a
 * notice the phone sent too would reach the person twice, about a tab the
 * desktop does not have. The phone shows the wait on its Terminals item.
 * A wait rebuilt from a replay is only a bell row: the app's earlier run may
 * already have told it. A wait is marked told only once something showed
 * it, so one whose send failed is told again after a reload.
 */
function tellWait(
  pty: number,
  session: AgentSession,
  ctx: Ctx,
  idle: boolean,
  replayed = false,
): void {
  if (isPhoneBuild()) return;
  const onTold = replayed ? undefined : ctx.told.telling(pty);
  route(session, "attention", ctx, idle, replayed, onTold);
}

/**
 * Brings `leafId`'s agent to where it stands, from however far behind: a
 * wait is told once, as a live one is, and a turn that ended while nobody
 * listened is shown without being told again. A replayed wait is one bell
 * row and stays unclaimed: the agent's first live ask for it is told.
 */
function catchUp(pty: number, leafId: number, now: Standing, ctx: Ctx): void {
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
  if (session) tellWait(pty, session, ctx, now.idle, now.replayed);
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
    if (leafId !== null) catchUp(pty, leafId, now, ctx);
  }
}

function handleSignal(
  sig: AgentSignal,
  ctx: Ctx,
  standing: Map<number, Standing>,
): void {
  const now = standingAfter(standing.get(sig.id), sig);
  if (now !== undefined) standing.set(sig.id, now);
  // Anything but a wait ends the one told: the next is a new wait.
  const waits =
    sig.kind === "now" ? sig.state === "attention" : sig.kind === "attention";
  if (!waits) ctx.told.ended(sig.id);
  const leafId = leafFor(sig.id, ctx.tabs);
  if (leafId === null) return;
  const store = useAgentStore.getState();
  // A page that missed the start, or every signal, takes up where the agent
  // stands instead of dropping what follows.
  if (
    sig.kind === "now" ||
    (sig.kind !== "started" && sig.kind !== "exited" && !store.sessions[leafId])
  ) {
    if (now !== undefined) catchUp(sig.id, leafId, now, ctx);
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
      if (session) tellWait(sig.id, session, ctx, sig.idle);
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

/**
 * Takes up what the desktop answered when the page asked where every
 * terminal stands. A wait a page of this browsing session told, or one
 * rebuilt from a replay, is only a bell row, and the agent's next live ask
 * is told; any other wait is told. `heard` holds the last live signal for
 * each terminal since the ask went out: the answer may be older than it, so
 * it only names the agent (see {@link nameAgent}). An answer of no agent
 * never ends a session the store holds.
 */
function takeAnswer(
  sig: AgentSignal,
  heard: Map<number, AgentSignal>,
  ctx: Ctx,
  standing: Map<number, Standing>,
): void {
  if (sig.kind !== "now") return;
  const live = heard.get(sig.id);
  if (live) {
    nameAgent(sig, live, ctx, standing);
    return;
  }
  if (sig.agent === null) {
    const leafId = leafFor(sig.id, ctx.tabs);
    if (leafId !== null && useAgentStore.getState().sessions[leafId]) return;
    handleSignal(sig, ctx, standing);
    return;
  }
  const replayed = sig.replayed === true || ctx.told.has(sig.id);
  handleSignal({ ...sig, replayed }, ctx, standing);
}

/**
 * Gives a terminal heard live since the ask the agent name only the answer
 * carries, in the bridge's standing and the store's session, so the agent's
 * next live ask is told. Each live signal was taken up itself, so this tells
 * nothing a live signal told. A live wait no session here could take was
 * told by nothing, so it is told now, as any wait is.
 */
function nameAgent(
  sig: Extract<AgentSignal, { kind: "now" }>,
  live: AgentSignal,
  ctx: Ctx,
  standing: Map<number, Standing>,
): void {
  // Only a start or a standing names the agent, and either is known here.
  if (
    sig.agent === null ||
    standing.get(sig.id) !== undefined ||
    live.kind === "now" ||
    live.kind === "started" ||
    live.kind === "exited"
  ) {
    return;
  }
  const now: Standing = {
    agent: sig.agent,
    state: live.kind,
    idle: live.idle,
    replayed: ctx.told.has(sig.id),
  };
  standing.set(sig.id, now);
  const leafId = leafFor(sig.id, ctx.tabs);
  if (leafId === null) return;
  if (!useAgentStore.getState().sessions[leafId]) {
    catchUp(sig.id, leafId, now, ctx);
    return;
  }
  const agent = sig.agent;
  useAgentStore.setState((s) => ({
    sessions: { ...s.sessions, [leafId]: { ...s.sessions[leafId], agent } },
  }));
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
  const [told] = useState(() => new ToldWaits());
  const ctxRef = useRef<Ctx>({
    tabs,
    activeId,
    activeSpaceId,
    focused,
    onActivate,
    told,
  });
  ctxRef.current = {
    tabs,
    activeId,
    activeSpaceId,
    focused,
    onActivate,
    told,
  };

  // By the desktop's terminal id: a signal for a terminal no pane here
  // shows yet is kept, and the pane takes it up once there is one.
  const standingRef = useRef(new Map<number, Standing>());

  useEffect(() => {
    let alive = true;
    let unlisten: (() => void) | undefined;
    const standing = standingRef.current;
    let heard: Map<number, AgentSignal> | null = null;
    listen<AgentSignal>("hylla:agent-signal", (e) => {
      heard?.set(e.payload.id, e.payload);
      handleSignal(e.payload, ctxRef.current, standing);
    })
      .then(async (u) => {
        if (!alive) {
          u();
          return;
        }
        unlisten = u;
        // The phone's link refuses this ask.
        if (isPhoneBuild()) return;
        // Asked only once listening, so no change falls between the answer
        // and the signals: a standing the desktop emitted before this page
        // listened, or before it reloaded, is not lost.
        const since = new Map<number, AgentSignal>();
        heard = since;
        try {
          const standings = await invoke<AgentSignal[]>("pty_agent_standings");
          if (!alive || !Array.isArray(standings)) return;
          for (const sig of standings) {
            takeAnswer(sig, since, ctxRef.current, standing);
          }
        } finally {
          heard = null;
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
