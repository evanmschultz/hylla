/**
 * A settings change an agent asks the person to approve (DL-631 item 2): why,
 * how many settings, and, on request, every one of them from and to. It is a
 * question on the board, so the desktop and the phone show it the same way,
 * and only Approve or Deny in the pinned box answers it.
 */

import { More } from "@/components/ui/fold-more";
import type {
  CardDecision,
  KanbanSettingChange,
  KanbanSettingsRequest,
} from "@/lib/hylla";
import type { ReactElement } from "react";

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
}: {
  change: KanbanSettingChange;
  open: boolean;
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
      {/* Heard as "from … to …"; seen as "… → …". */}
      <span className="text-body break-words">
        <span className="sr-only">from </span>
        <span data-setting-from="">{from}</span>
        <span aria-hidden="true"> → </span>
        <span className="sr-only"> to </span>
        <span data-setting-to="" className="font-bold">
          {to}
        </span>
      </span>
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
  const list = (
    <ul aria-label="Every change" className="flex flex-col gap-1.5">
      {request.changes.map((c) => (
        <ChangeLine key={`${c.setting}\n${c.field}`} change={c} open={open} />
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
          <br />
          Approve will not apply it. Deny it, and the agent can ask again.
        </p>
      )}
      {reason !== "" && <p className="text-body break-words">{reason}</p>}
      <p className="text-body">
        {open ? (
          <>
            {settingsCount(n)} would change.
            <br />
            Nothing changes until you approve.
          </>
        ) : (
          `Asked to change ${settingsCount(n)}.`
        )}
      </p>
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
 * What the card says when the decision it holds was found by reading it,
 * after the person's own `asked` got no response: the outcome, and whether
 * it was theirs.
 */
export function decidedAs(
  asked: CardDecision,
  approved: boolean,
  shown: number,
): string {
  const held: CardDecision = approved ? "approve" : "deny";
  if (held === asked) return decidedMessage(held, shown);
  return approved
    ? `This was already approved: ${changesCount(shown)} applied.`
    : "This was already denied: nothing changed.";
}
