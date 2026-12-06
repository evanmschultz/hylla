import { sendNotice } from "@/modules/notices/send";
import { PRIVATE_TITLE, privateNotice } from "@/modules/notices/text";
import { usePreferencesStore } from "@/modules/settings/preferences";
import { ptyIdForLeaf } from "@/modules/terminal";
import { showAgentToast } from "../components/AgentToast";
import { useAgentStore } from "../store/agentStore";
import { osNotify } from "./notify";
import type { AgentSource, NotificationKind } from "./types";

type RouteArgs = {
  source: AgentSource;
  agent: string;
  kind: NotificationKind;
  title: string;
  body?: string;
  focused: boolean;
  /** True when the user is currently looking at this agent. */
  visible: boolean;
  /** Allow an in-app toast when focused but not looking at the agent. */
  allowToast: boolean;
  tabId?: number;
  leafId?: number;
  /** The terminal is a private tab. */
  private?: boolean;
  /** A terminal's wait that is its agent's idle prompt: nothing was asked. */
  idle?: boolean;
  /** Only a bell row: no toast, no system notice, nothing to the phone. */
  bellOnly?: boolean;
  onActivate: () => void;
  /** Runs once a terminal's wait was handed on and something showed it. */
  onTold?: () => void;
};

export function routeAgentNotification({
  source,
  agent,
  kind,
  title,
  body,
  focused,
  visible,
  allowToast,
  tabId = 0,
  leafId = 0,
  private: isPrivate = false,
  idle = false,
  bellOnly = false,
  onActivate,
  onTold,
}: RouteArgs): void {
  // The switch someone may have turned off before Notices existed stays an
  // opt-out for everything an agent says, a terminal's wait included.
  if (!usePreferencesStore.getState().agentNotifications) return;

  const terminal =
    source === "terminal"
      ? {
          kind: "terminal" as const,
          tabId,
          leafId,
          session: ptyIdForLeaf(leafId),
        }
      : undefined;

  if (bellOnly) {
    useAgentStore.getState().pushNotification({
      source,
      agent,
      kind,
      tabId,
      leafId,
      session: terminal?.session ?? null,
      read: focused && visible,
    });
    return;
  }

  // A terminal waiting for the person is a notice: the declared Notices
  // choices decide where it goes, on the desktop and the phone.
  if (terminal && kind === "attention") {
    const out = isPrivate
      ? privateNotice("attention")
      : { title, body: body ?? "" };
    void sendNotice(
      {
        kind: "attention",
        title: out.title,
        body: out.body,
        durationMs: null,
        target: terminal,
        windowFocused: focused,
        looking: visible,
        private: isPrivate,
        idle,
      },
      {
        agent,
        onOpen: onActivate,
        showToast: () => showAgentToast({ agent, title, body, onActivate }),
      },
    ).then((outcome) => {
      // A send that failed showed nothing: the wait is not told.
      if (outcome) onTold?.();
    });
    return;
  }

  if (focused && visible) return;

  useAgentStore.getState().pushNotification({
    source,
    agent,
    kind,
    tabId,
    leafId,
    session: terminal?.session ?? null,
  });

  if (!focused) {
    // A system banner can show on a locked or shared screen: a private tab's
    // names neither the agent nor the tab. A click opens the terminal.
    if (isPrivate) void osNotify(PRIVATE_TITLE.agent_finished, "", terminal);
    else void osNotify(title, body ?? agent, terminal);
    return;
  }
  if (allowToast) {
    showAgentToast({ agent, title, body, onActivate });
  }
}
