import { listen } from "@tauri-apps/api/event";
import {
  ListenRefused,
  sayListenRefused,
} from "@/modules/notices/listenRefused";

type AgentSignal = { id: number; kind: string };

export const AGENT_SIGNAL_EVENT = "hylla:agent-signal";

const active = new Set<number>();
let onExited: ((ptyId: number) => void) | null = null;
let bound = false;

// Covers shells without an OSC 133 C preexec hook (pwsh): the Rust detector
// arms via the Claude Code OSC 777 marker and reports per-pty lifecycle.
// Started by the first terminal that opens, never at import: a module many
// others import would otherwise subscribe whenever it happened to load.
export function ensureAgentActivityListener(
  exited: (ptyId: number) => void,
): void {
  onExited = exited;
  if (bound || typeof window === "undefined") return;
  bound = true;
  void listen<AgentSignal>(AGENT_SIGNAL_EVENT, (e) => {
    if (e.payload.kind === "started") {
      active.add(e.payload.id);
    } else if (e.payload.kind === "exited") {
      active.delete(e.payload.id);
      onExited?.(e.payload.id);
    }
  }).catch((e: unknown) => {
    // A refused listen is a real answer (a phone link that does not declare
    // it); it is said, never left as an unhandled rejection.
    sayListenRefused(
      new ListenRefused(
        AGENT_SIGNAL_EVENT,
        "agent runs in terminals will not be heard",
        {
          title: "Hylla cannot follow agent runs in terminals.",
          body: "A hidden terminal running an agent may stop drawing its output live.",
        },
        e,
      ),
    );
  });
}

export function isAgentActivePty(ptyId: number): boolean {
  return active.has(ptyId);
}
