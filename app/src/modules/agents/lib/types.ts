export type AgentStatus = "working" | "waiting";

export type AgentSource = "terminal" | "local";

export type AgentSignalKind =
  | "started"
  | "working"
  | "attention"
  | "finished"
  | "exited";

export type AgentSignal = {
  id: number;
  kind: AgentSignalKind;
  agent: string | null;
  /** An `attention` that is the agent's idle prompt: nothing was asked. */
  idle: boolean;
};

export type AgentSession = {
  leafId: number;
  tabId: number;
  agent: string;
  status: AgentStatus;
  startedAt: number;
  lastActivityAt: number;
  attentionSince: number | null;
  /** This wait for the person was already a notice; set until the state changes. */
  attentionNoticed?: boolean;
};

export type AgentNotification = {
  id: string;
  source: AgentSource;
  leafId: number;
  tabId: number;
  agent: string;
  kind: NotificationKind;
  at: number;
  read: boolean;
  /** What the row says, for a notice that is not about one agent. */
  title?: string;
  /** The board question, or comment, a `question` or `comment` row opens. */
  questionId?: string;
};

/**
 * `command`: a long command ended. `question`: a board question waits.
 * `comment`: someone else commented on a board card.
 */
export type NotificationKind =
  | "attention"
  | "finished"
  | "error"
  | "command"
  | "question"
  | "comment";

export type LocalAgentState = {
  agent: string;
  status: AgentStatus;
} | null;
