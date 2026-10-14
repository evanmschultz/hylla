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
function ChangeLine({ change }: { change: KanbanSettingChange }): ReactElement {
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
    </li>
  );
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
  const list = (
    <ul aria-label="Every change" className="flex flex-col gap-1.5">
      {request.changes.map((c) => (
        <ChangeLine key={`${c.setting}\n${c.field}`} change={c} />
      ))}
    </ul>
  );
  return (
    <div data-testid="kanban-settings-request" className="flex flex-col gap-2">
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
        startsOpen={open && n <= SHOWN_OPEN}
      >
        {list}
      </More>
    </div>
  );
}

/** The answer's words as the board will hold them, before it is read back. */
export function decisionBody(decision: CardDecision, comment: string): string {
  if (decision === "approve") return "Approved.";
  const said = comment.trim();
  return said === ""
    ? "Denied. Nothing was changed."
    : `Denied. Nothing was changed.\n\n${said}`;
}

/** What the card says once the decision is accepted. */
export function decidedMessage(decision: CardDecision): string {
  return decision === "approve"
    ? "Approved. The change is applied."
    : "Denied. Nothing was changed.";
}
