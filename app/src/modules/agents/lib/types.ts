export type AgentStatus = "working" | "waiting";

export type AgentSource = "terminal" | "local";

export type AgentSignalKind =
  | "started"
  | "working"
  | "attention"
  | "finished"
  | "exited";

/** Where an agent stands between signals: the last one's kind. */
export type AgentState = "working" | "attention" | "finished";

/**
 * What `hylla:agent-signal` carries (`AgentSignal` and `AgentNowSignal` in
 * `src-tauri/src/modules/pty/agent_detect.rs`).
 */
export type AgentSignal =
  | {
      id: number;
      kind: AgentSignalKind;
      agent: string | null;
      /** An `attention` that is the agent's idle prompt: nothing was asked. */
      idle: boolean;
    }
  | {
      id: number;
      /**
       * The whole of where the terminal's agent stands, told to a page that
       * was away for the signals that put it there.
       */
      kind: "now";
      /** null while no agent runs in the terminal. */
      agent: string | null;
      state: AgentState | null;
      idle: boolean;
      /**
       * Rebuilt from the terminal's replay as a page attached: an earlier run
       * of the app may already have told this wait, so it is only a bell row
       * until the agent asks again live.
       */
      replayed?: boolean;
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
  /**
   * This wait, rebuilt from a replay, is already a bell row; set until the
   * state changes. It is not a notice: the first live ask is still told.
   */
  attentionBelled?: boolean;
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
  /** The desktop terminal it is about; its number never repeats. */
  session?: number | null;
  /** The shell that terminal ran when the notice was kept. */
  shellPid?: number | null;
  /**
   * Kept by another page, whose tab and pane numbers mean nothing here
   * (`tabId` and `leafId` are 0): its terminal is found by `session`.
   */
  elsewhere?: boolean;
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
