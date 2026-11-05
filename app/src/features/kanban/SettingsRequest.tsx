/**
 * A settings change an agent asks the person to approve (DL-631 item 2): why,
 * how many settings, and, on request, every one of them from and to. It is a
 * question on the board, so the desktop and the phone show it the same way,
 * and only Approve or Deny in the pinned box answers it.
 */

import { More } from "@/components/ui/fold-more";
import type {
  CardDecision,
  KanbanHowLong,
  KanbanSettingChange,
  KanbanSettingsRequest,
} from "@/lib/hylla";
import { type ReactElement, useEffect, useState } from "react";

/** How many settings, in words. */
export function settingsCount(n: number): string {
  return `${n} ${n === 1 ? "setting" : "settings"}`;
}

/** At most this many changes show unasked; more fold behind "Every change". */
const SHOWN_OPEN = 3;

/** What a value reads as, where it is not set. */
function valueText(value: string | null | undefined, absent: string): string {
  return value == null ? absent : value;
}

/**
 * One change. Its words come from the desktop, which names every setting
 * from one table, so the card, the phone's push and the agent's answer say
 * the same name.
 */
function ChangeLine({
  change,
  open,
  over,
}: {
  change: KanbanSettingChange;
  open: boolean;
  /** The time the request asked for is over, so nothing would change. */
  over: boolean;
}): ReactElement {
  const label = change.words;
  const from = valueText(label.from, "not set");
  const to = valueText(label.to, "removed");
  return (
    <li
      data-setting-change=""
      className="flex flex-col gap-0.5 rounded-md border px-3 py-2"
    >
      <span data-setting-name="" className="text-label break-words">
        {label.name}
      </span>
      {label.place != null && (
        <span
          data-setting-where=""
          className="text-label text-muted-foreground break-words"
        >
          {label.place}
        </span>
      )}
      {label.sentence != null ? (
        <span data-setting-sentence="" className="text-body break-words">
          {/* Once decided, a live sentence would still say what "would be",
              before a board read brings the record's own words. */}
          {!open
            ? `Asked for: ${to}.`
            : over
              ? `Now: ${from}.`
              : label.sentence}
        </span>
      ) : (
        // Heard as "from … to …"; seen as "… → …".
        <span className="text-body break-words">
          <span className="sr-only">from </span>
          <span data-setting-from="">{from}</span>
          <span aria-hidden="true"> → </span>
          <span className="sr-only"> to </span>
          <span data-setting-to="" className="font-bold">
            {to}
          </span>
        </span>
      )}
      {open && change.asked_from != null && (
        <span data-setting-changed="" className="text-body break-words">
          {changedSince(from)}
        </span>
      )}
    </li>
  );
}

/** What a change that moved after it was asked says, before Approve. */
export function changedSince(now: string): string {
  return `Changed since asked: now ${now}`;
}

/** Whether any change in `request` moved after it was asked. */
function anyChangedSince(request: KanbanSettingsRequest): boolean {
  return request.changes.some((c) => c.asked_from != null);
}

/**
 * A moment in the reader's own time, since a reader should never have to
 * convert one: "11:49 AM", with the day when it is not today. `where` is for a
 * test; a person's screen uses its own locale and zone.
 */
export function untilWords(
  until: string,
  now: Date,
  where: { locale?: string; timeZone?: string } = {},
): string {
  const at = new Date(until);
  if (Number.isNaN(at.getTime())) return until;
  const { locale, timeZone } = where;
  const time = at.toLocaleTimeString(locale, {
    hour: "numeric",
    minute: "2-digit",
    timeZone,
  });
  const day = (d: Date) => d.toLocaleDateString(locale, { timeZone });
  const said =
    day(at) === day(now)
      ? time
      : `${at.toLocaleDateString(locale, {
          weekday: "short",
          month: "short",
          day: "numeric",
          timeZone,
        })}, ${time}`;
  // Some engines put a narrow no-break space before AM, which reads as no space.
  return said.replace(/ /g, " ");
}

/** Whether the time a timed ask named is over at `now`: its end is exclusive. */
function timeIsOver(how: KanbanHowLong, now: Date): boolean {
  return new Date(how.until).getTime() <= now.getTime();
}

/**
 * How long a timed ask holds, whole and in plain words. Once its time is over it
 * says so instead, and why Approve is no longer there.
 */
export function howLongLine(
  how: KanbanHowLong,
  now: Date,
  where: { locale?: string; timeZone?: string } = {},
): string {
  const until = untilWords(how.until, now, where);
  return timeIsOver(how, now)
    ? `This asked for a time that ended at ${until}. It can no longer be approved. ${how.session} can ask again.`
    : `For ${how.length} from when ${how.session} asked, until ${until}. Then it goes back to ${how.returns_to}.`;
}

/** `setTimeout` takes a longer delay as no delay at all. */
const LONGEST_TIMER_MS = 2 ** 31 - 1;

/**
 * Hands `redraw` the time once `until` arrives, since nothing else draws a card
 * left open. `null` waits for nothing. An end past the longest delay takes more
 * than one wait, and only the last of them draws.
 */
function useRedrawAt(until: string | null, redraw: (now: Date) => void): void {
  useEffect(() => {
    if (until === null) return;
    const end = new Date(until).getTime();
    if (Number.isNaN(end)) return;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const wait = (): void => {
      const left = end - Date.now();
      if (left <= 0) redraw(new Date());
      else timer = setTimeout(wait, Math.min(left, LONGEST_TIMER_MS));
    };
    wait();
    return () => clearTimeout(timer);
  }, [until, redraw]);
}

/**
 * The time a timed ask is judged at, and whether it is over while `open`. The
 * time is state, never read in the render: the React Compiler keeps a value a
 * render computes until an input changes, so a clock read there never moves.
 */
function useAskTime(
  request: KanbanSettingsRequest | undefined,
  open: boolean,
): { over: boolean; now: Date } {
  const [now, setNow] = useState(() => new Date());
  const how = request?.how_long;
  const over = open && how != null && timeIsOver(how, now);
  useRedrawAt(open && !over ? (how?.until ?? null) : null, setNow);
  return { over, now };
}

/**
 * Whether the time `request` asked for is over while it is still `open`. Its
 * caller draws again at the end, since nothing else does on a card left open.
 */
export function useAskOver(
  request: KanbanSettingsRequest | undefined,
  open: boolean,
): boolean {
  return useAskTime(request, open).over;
}

/**
 * The request as the person reads it before deciding. `ofId` names the
 * question, so the fold says which request it opens.
 */
export function SettingsRequestView({
  request,
  ofId,
  open,
}: {
  request: KanbanSettingsRequest;
  ofId: string;
  /** Still waiting for the person's decision. */
  open: boolean;
}): ReactElement {
  const n = request.changes.length;
  const reason = request.reason?.trim() ?? "";
  const stale = open && anyChangedSince(request);
  // The desktop refuses a yes once the time is over, so the card stops saying
  // that a change would happen.
  const { over, now } = useAskTime(request, open);
  const list = (
    <ul aria-label="Every change" className="flex flex-col gap-1.5">
      {request.changes.map((c) => (
        <ChangeLine
          key={`${c.setting}\n${c.field}`}
          change={c}
          open={open}
          over={over}
        />
      ))}
    </ul>
  );
  return (
    <div data-testid="kanban-settings-request" className="flex flex-col gap-2">
      {stale && (
        // Said first, so it is read before Approve is reached.
        <p
          data-testid="kanban-settings-stale"
          role="note"
          className="text-body break-words font-bold"
        >
          A setting changed since this was asked.
          {!over && (
            <>
              <br />
              Approve will not apply it. Deny it, and the agent can ask again.
            </>
          )}
        </p>
      )}
      {reason !== "" && <p className="text-body break-words">{reason}</p>}
      <p className="text-body">
        {open && !over ? (
          <>
            {settingsCount(n)} would change.
            <br />
            Nothing changes until you approve.
          </>
        ) : (
          `Asked to change ${settingsCount(n)}.`
        )}
      </p>
      {open && request.how_long != null && (
        // Polite and there from the start, so the end, which also turns Approve
        // off, is heard as it comes.
        <p
          data-testid="kanban-settings-how-long"
          aria-live="polite"
          className="text-body break-words"
        >
          {howLongLine(request.how_long, now)}
        </p>
      )}
      <More
        title={`Every change (${n})`}
        ofId={ofId}
        testId="kanban-settings-changes"
        startsOpen={open && (n <= SHOWN_OPEN || stale)}
      >
        {list}
      </More>
    </div>
  );
}

/** How many changes, in words: the count the request showed the person. */
function changesCount(n: number): string {
  return `${n} ${n === 1 ? "change" : "changes"}`;
}

/**
 * The answer's words as the board will hold them, before it is read back.
 * `shown` is how many changes the request showed.
 */
export function decisionBody(
  decision: CardDecision,
  comment: string,
  shown: number,
): string {
  if (decision === "approve")
    return `Approved. ${changesCount(shown)} applied.`;
  const said = comment.trim();
  return said === ""
    ? "Denied. Nothing was changed."
    : `Denied. Nothing was changed.\n\n${said}`;
}

/**
 * What the card says once the decision is accepted, as the card's body will
 * say it. `shown` is how many changes the request showed.
 */
export function decidedMessage(decision: CardDecision, shown: number): string {
  return decision === "approve"
    ? `Approved: ${changesCount(shown)} applied.`
    : "Denied: nothing changed.";
}

/**
 * The desktop's words for a yes that came after the time it asked for
 * (`hylla_settings::TIMED_ASK_ENDED`). No typed field carries that case: the
 * decision records it as not approved, and these words are the answer's whole
 * body only when the desktop judged it so.
 */
export const TIMED_ASK_ENDED =
  "This asked for a time that has ended, so nothing changed. The asker can ask again.";

/**
 * What the card says when the desktop did not accept the person's own `asked`
 * and a decision is held all the same: the outcome, and whether it was theirs.
 * `body` is the answer's words. A late yes says its refusal, since the person
 * pressed Approve and nobody denied it.
 */
export function decidedAs(
  asked: CardDecision,
  approved: boolean,
  shown: number,
  body: string,
): string {
  if (body === TIMED_ASK_ENDED) return TIMED_ASK_ENDED;
  const held: CardDecision = approved ? "approve" : "deny";
  if (held === asked) return decidedMessage(held, shown);
  return approved
    ? `This was already approved: ${changesCount(shown)} applied.`
    : "This was already denied: nothing changed.";
}
