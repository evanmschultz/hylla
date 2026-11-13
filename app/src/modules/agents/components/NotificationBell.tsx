import { Button } from "@/components/ui/button";
import { CountBubble, newWords } from "@/components/ui/count-bubble";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { linkedWhatOf } from "@/lib/questionLink";
import { cn } from "@/lib/utils";
import { openQuestion } from "@/modules/notices/open";
import { ADDED_HEADING } from "@/modules/notices/text";
import {
  computerWord,
  useKnownDesktopName,
} from "@/modules/terminal/lib/desktopName";
import {
  CheckmarkCircle02Icon,
  Loading03Icon,
  Notification01Icon,
  Notification03Icon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { invoke } from "@tauri-apps/api/core";
import { useMemo, useRef, useState } from "react";
import { AgentIcon } from "../lib/agentIcon";
import { displayAgent } from "../lib/format";
import type { AgentNotification, AgentStatus } from "../lib/types";
import { useAgentStore } from "../store/agentStore";
import { useAgentAttention } from "../store/attention";

/** The terminal a notice kept by another page names, by the desktop's number. */
export type ElsewhereTarget = {
  session: number | null;
  shellPid: number | null;
};

type Props = {
  onActivate: (tabId: number, leafId: number) => void;
  onActivateLocal: () => void;
  /** Opens the terminal of a notice another page kept, or says it is gone. */
  onOpenElsewhere: (target: ElsewhereTarget) => void;
  /** On a phone: a word button sized to tap, beside Commands and Settings. */
  touch?: boolean;
  /** A row took the person somewhere: what holds the bell gets out of the way. */
  onWent?: () => void;
};

/**
 * The heading the computer's Settings shows the list under, word for word
 * (`COMMANDS_PLACE` in `src-tauri/src/modules/remote/rpc.rs`).
 */
const COMMANDS_PLACE = "What the phone may start";

/**
 * Why the bell shows less than it could, and where the computer's owner allows
 * it. The computer is named as every other line names it, so one computer is
 * never two names on one screen.
 */
function Barred({
  what,
  computer,
}: {
  what: "see" | "change";
  computer: string | null;
}) {
  return (
    <>
      <p>{`${computerWord(true, computer)} does not let this device ${what} notifications.`}</p>
      <p>{`To allow it, open Hylla on ${computerWord(false, computer)}, then Settings > Pairing > ${COMMANDS_PLACE}.`}</p>
    </>
  );
}

function relativeTime(ts: number): string {
  const s = Math.floor((Date.now() - ts) / 1000);
  if (s < 60) return "just now";
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m ago`;
  const h = Math.floor(m / 60);
  if (h < 24) return `${h}h ago`;
  return `${Math.floor(h / 24)}d ago`;
}

function StatusRow({
  agent,
  status,
  onClick,
  touch,
}: {
  agent: string;
  status: AgentStatus;
  onClick: () => void;
  touch: boolean;
}) {
  const waiting = status === "waiting";
  return (
    <button
      type="button"
      onClick={onClick}
      className={cn(
        "flex w-full items-center gap-2.5 rounded-lg px-2 py-2 text-left transition-colors hover:bg-accent",
        touch && "min-h-(--touch-target)",
      )}
    >
      <AgentIcon
        agent={agent}
        size={16}
        className="shrink-0 text-muted-foreground"
      />
      <span className="flex-1 truncate text-body text-foreground">
        {displayAgent(agent)}
      </span>
      <span
        className={cn(
          "flex items-center gap-1.5 text-small",
          // An agent waiting on the person: bold marks it (DL-598 item 4).
          waiting ? "font-bold text-primary" : "text-muted-foreground",
        )}
      >
        {waiting ? <span className="size-1.5 rounded-full bg-primary" /> : null}
        {waiting ? "waiting" : "working"}
      </span>
    </button>
  );
}

/** What an agent's or a command's row says after its name. */
const NOTIF_LABEL: Record<
  Exclude<AgentNotification["kind"], keyof typeof BOARD_KIND>,
  string
> = {
  attention: "needs input",
  finished: "finished",
  error: "failed",
  command: "finished",
};

/**
 * What a board notice is, said first: its title can be long and is the part
 * cut short, so the kind always shows.
 */
const BOARD_KIND = {
  question: "Question",
  comment: "Comment",
} as const;

function isBoardKind(
  kind: AgentNotification["kind"],
): kind is keyof typeof BOARD_KIND {
  return kind in BOARD_KIND;
}

/**
 * What a board row says first. The bell keeps an add of the developer to a
 * card as a comment, the one kind it has for news on a card; that row opens
 * the card itself, so it says what happened instead.
 */
function boardKindWords(
  kind: keyof typeof BOARD_KIND,
  questionId: string | undefined,
): string {
  if (
    kind === "comment" &&
    questionId !== undefined &&
    linkedWhatOf(questionId) === "card"
  )
    return ADDED_HEADING;
  return BOARD_KIND[kind];
}

const HOOK_AGENTS = ["claude", "codex", "gemini"] as const;

/** The phone's list: the screen's usual gutter, and the desktop list's width at most. */
const PHONE_GUTTER = 16;
const PHONE_LIST_MAX = 320;

function HookAgentRow({
  id,
  label,
  ready,
  installing,
  onEnable,
  touch,
}: {
  id: string;
  label: string;
  ready: boolean;
  installing: boolean;
  onEnable: () => void;
  touch: boolean;
}) {
  return (
    <div className="flex items-center gap-2 px-2 py-1">
      <AgentIcon
        agent={id}
        size={14}
        className="shrink-0 text-muted-foreground"
      />
      <span className="flex-1 truncate text-body text-muted-foreground">
        {label}
      </span>
      {ready ? (
        <span className="flex items-center gap-1 text-small text-primary">
          <HugeiconsIcon
            icon={CheckmarkCircle02Icon}
            size={13}
            strokeWidth={1.75}
          />
          enabled
        </span>
      ) : (
        <button
          type="button"
          onClick={onEnable}
          disabled={installing}
          className={cn(
            "flex items-center gap-1 rounded-md px-1.5 py-0.5 text-label text-muted-foreground transition-colors hover:bg-accent hover:text-foreground disabled:opacity-60",
            touch &&
              "min-h-(--touch-target) min-w-(--touch-target) justify-center px-2.5",
          )}
        >
          {installing ? (
            <HugeiconsIcon
              icon={Loading03Icon}
              size={12}
              strokeWidth={1.75}
              className="animate-spin"
            />
          ) : null}
          {installing ? "Enabling" : "Enable"}
        </button>
      )}
    </div>
  );
}

function NotificationRow({
  n,
  onClick,
  touch,
}: {
  n: AgentNotification;
  onClick: () => void;
  touch: boolean;
}) {
  // A phone row is too narrow to cut titles short: rows that start alike
  // would read the same, so there the whole title wraps.
  const fit = touch ? "whitespace-normal break-words" : "truncate";
  return (
    <button
      type="button"
      onClick={onClick}
      className={cn(
        "flex w-full gap-2.5 rounded-lg px-2 py-2 text-left transition-colors hover:bg-accent",
        touch ? "min-h-(--touch-target) items-start" : "items-center",
      )}
    >
      <span
        className={cn(
          "flex w-4 shrink-0 items-center justify-center",
          // Level with the first line of a wrapped title.
          touch && "h-[1lh] text-body",
        )}
      >
        {n.kind === "finished" || n.kind === "command" ? (
          <HugeiconsIcon
            icon={CheckmarkCircle02Icon}
            size={15}
            strokeWidth={1.75}
            className="text-muted-foreground"
          />
        ) : (
          <span
            className={cn(
              "size-1.5 rounded-full",
              n.kind === "error" ? "bg-destructive" : "bg-primary",
            )}
          />
        )}
      </span>
      {isBoardKind(n.kind) ? (
        // The separator is the row's own text, never inside an element, so
        // its spaces stay in the row's name. On a phone a title too long for
        // the first line takes the next one whole, not a column beside it.
        <span
          className={cn(
            "flex min-w-0 flex-1 gap-1 text-body text-foreground",
            touch && "flex-wrap",
          )}
        >
          <span className="shrink-0" data-board-kind="">
            {boardKindWords(n.kind, n.questionId)}
          </span>
          {" · "}
          <span className={cn("min-w-0", fit)}>
            {n.title ?? displayAgent(n.agent)}
          </span>
        </span>
      ) : (
        <span className={cn("min-w-0 flex-1 text-body text-foreground", fit)}>
          <span>{n.title ?? displayAgent(n.agent)}</span>{" "}
          <span className="text-muted-foreground">{NOTIF_LABEL[n.kind]}</span>
        </span>
      )}
      <span
        className={cn(
          "shrink-0 text-small tabular-nums text-muted-foreground",
          touch && "leading-(--text-body--line-height)",
        )}
      >
        {relativeTime(n.at)}
      </span>
    </button>
  );
}

export function NotificationBell({
  onActivate,
  onActivateLocal,
  onOpenElsewhere,
  touch = false,
  onWent,
}: Props) {
  const [open, setOpen] = useState(false);
  const [hooks, setHooks] = useState<Record<string, boolean>>({});
  const [installing, setInstalling] = useState<string | null>(null);
  const sessions = useAgentStore((s) => s.sessions);
  const localAgent = useAgentStore((s) => s.localAgent);
  const notifications = useAgentStore((s) => s.notifications);
  const barred = useAgentStore((s) => s.notificationsBarred);
  const changesBarred = useAgentStore((s) => s.notificationChangesBarred);
  // A list it may not read says the wider thing; a change refused says less.
  const refused = barred ? "see" : changesBarred ? "change" : null;
  const computer = useKnownDesktopName();
  const markAllRead = useAgentStore((s) => s.markAllRead);
  const clearNotifications = useAgentStore((s) => s.clearNotifications);
  const dismissNotification = useAgentStore((s) => s.dismissNotification);

  const active = useMemo(() => Object.values(sessions), [sessions]);
  const activeCount = active.length + (localAgent ? 1 : 0);
  const badge = useAgentAttention();

  const refreshHooks = () => {
    for (const id of HOOK_AGENTS) {
      invoke<boolean>("agent_hooks_status", { agent: id })
        .then((ok) => setHooks((h) => ({ ...h, [id]: ok })))
        .catch(() => setHooks((h) => ({ ...h, [id]: false })));
    }
  };

  // On a phone the bell sits in the drawer, which is narrower than the screen:
  // the list keeps inside it, with a gutter each side.
  const triggerRef = useRef<HTMLButtonElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  const [drawer, setDrawer] = useState<{ el: Element; width: number } | null>(
    null,
  );

  const onOpenChange = (next: boolean) => {
    setOpen(next);
    if (next && touch) {
      const el = triggerRef.current?.closest('[data-slot="sheet-content"]');
      setDrawer(
        el
          ? {
              el,
              width: Math.min(
                PHONE_LIST_MAX,
                el.getBoundingClientRect().width - 2 * PHONE_GUTTER,
              ),
            }
          : null,
      );
    }
    if (next) {
      markAllRead();
      refreshHooks();
    }
  };

  const enableHooks = async (id: string) => {
    setInstalling(id);
    try {
      await invoke("agent_enable_hooks", { agent: id });
      setHooks((h) => ({ ...h, [id]: true }));
    } catch {
      setHooks((h) => ({ ...h, [id]: false }));
    } finally {
      setInstalling(null);
    }
  };

  // A row that took the person somewhere put focus there: a terminal, or a
  // question's answer box. The popover closing a moment later must not take
  // focus back to the bell.
  const wentSomewhere = useRef(false);

  const activate = (tabId: number, leafId: number) => {
    wentSomewhere.current = true;
    onActivate(tabId, leafId);
    setOpen(false);
    onWent?.();
  };

  const activateLocal = () => {
    wentSomewhere.current = true;
    onActivateLocal();
    setOpen(false);
    onWent?.();
  };

  // An opened notice has done its job, so it leaves the list.
  const activateNotification = (n: AgentNotification) => {
    wentSomewhere.current = true;
    dismissNotification(n.id);
    if (n.source === "local") activateLocal();
    else if (n.questionId !== undefined) {
      setOpen(false);
      openQuestion(n.questionId);
      onWent?.();
    } else if (n.elsewhere) {
      setOpen(false);
      onOpenElsewhere({
        session: n.session ?? null,
        shellPid: n.shellPid ?? null,
      });
      onWent?.();
    } else activate(n.tabId, n.leafId);
  };

  const empty = activeCount === 0 && notifications.length === 0;

  return (
    // On a phone the drawer is a modal sheet that blocks touch scrolling
    // outside itself, and the list is portalled out of it: a modal list takes
    // that lock over, so every notice can be scrolled to.
    <Popover open={open} onOpenChange={onOpenChange} modal={touch}>
      <PopoverTrigger asChild>
        {touch ? (
          <Button
            ref={triggerRef}
            variant="ghost"
            size="touch"
            className="relative text-label text-muted-foreground"
            aria-label={`Notifications${newWords(badge)}`}
          >
            <HugeiconsIcon
              icon={Notification01Icon}
              size={16}
              strokeWidth={1.75}
            />
            Notifications
            <CountBubble count={badge} />
          </Button>
        ) : (
          <Button
            variant="ghost"
            size="icon"
            className="relative size-7 shrink-0 rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
            title="Agent notifications"
            aria-label={`Agent notifications${newWords(badge)}`}
          >
            <HugeiconsIcon
              icon={Notification01Icon}
              size={16}
              strokeWidth={1.75}
            />
            <CountBubble count={badge} className="absolute -top-1 -right-1.5" />
          </Button>
        )}
      </PopoverTrigger>
      <PopoverContent
        ref={contentRef}
        // On a phone the bell sits at the drawer's left: the list opens from
        // there and keeps a gutter from every screen edge.
        align={touch ? "start" : "end"}
        collisionPadding={touch ? PHONE_GUTTER : undefined}
        collisionBoundary={touch ? drawer?.el : undefined}
        style={touch && drawer ? { width: `${drawer.width}px` } : undefined}
        sideOffset={8}
        className={cn(
          "overflow-hidden p-0 gap-0.5",
          touch ? "w-[min(20rem,calc(100vw-2rem))]" : "w-80",
        )}
        onCloseAutoFocus={(e) => {
          if (wentSomewhere.current) e.preventDefault();
          wentSomewhere.current = false;
        }}
      >
        <div className="flex h-10 items-center gap-2 px-3 pt-0.5">
          <span className="flex gap-1 text-section text-foreground">
            Notifications
          </span>
          <div className="ml-auto flex items-center gap-2">
            {activeCount > 0 ? (
              <span className="rounded-sm bg-accent px-1.5 py-0.5 text-small tabular-nums text-muted-foreground">
                {activeCount} active
              </span>
            ) : null}
            {notifications.length > 0 ? (
              <Button
                variant="ghost"
                size={touch ? "touch" : "sm"}
                onClick={() => {
                  clearNotifications();
                  // The button leaves with the list: focus stays in the panel,
                  // never dropped to the page.
                  contentRef.current?.focus();
                }}
                className="text-label text-muted-foreground"
              >
                Clear all
              </Button>
            ) : null}
          </div>
        </div>

        {empty ? (
          <div className="border-t border-border/60 px-3 py-5 text-center text-body leading-relaxed text-muted-foreground">
            {refused !== null ? (
              <Barred what={refused} computer={computer} />
            ) : (
              <>
                <p>No notifications.</p>
                <p>Agents and the board will show new ones here.</p>
              </>
            )}
          </div>
        ) : (
          <>
            {refused !== null ? (
              <div className="border-t border-border/60 px-3 py-3 text-center text-body leading-relaxed text-muted-foreground">
                <Barred what={refused} computer={computer} />
              </div>
            ) : null}
            <div className="max-h-80 overflow-y-auto border-t border-border/60 p-1">
              {localAgent ? (
                <StatusRow
                  agent={localAgent.agent}
                  status={localAgent.status}
                  touch={touch}
                  onClick={activateLocal}
                />
              ) : null}
              {active.map((s) => (
                <StatusRow
                  key={s.leafId}
                  agent={s.agent}
                  status={s.status}
                  touch={touch}
                  onClick={() => activate(s.tabId, s.leafId)}
                />
              ))}
              {activeCount > 0 && notifications.length > 0 ? (
                <div className="mx-2 my-1 h-px bg-border/50" />
              ) : null}
              {notifications.map((n) => (
                <NotificationRow
                  key={n.id}
                  n={n}
                  touch={touch}
                  onClick={() => activateNotification(n)}
                />
              ))}
            </div>
          </>
        )}

        <div className="border-t border-border/60 p-1">
          <div className="flex items-center gap-1.5 px-2 pt-1 pb-0.5 text-small uppercase tracking-wide text-muted-foreground/70">
            <HugeiconsIcon
              icon={Notification03Icon}
              size={11}
              strokeWidth={2}
            />
            Agent alerts
          </div>
          {HOOK_AGENTS.map((id) => (
            <HookAgentRow
              key={id}
              id={id}
              label={displayAgent(id)}
              ready={hooks[id] === true}
              installing={installing === id}
              onEnable={() => enableHooks(id)}
              touch={touch}
            />
          ))}
        </div>
      </PopoverContent>
    </Popover>
  );
}
