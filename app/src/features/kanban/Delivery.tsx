/**
 * Under each item that was sent to someone, one line per state saying how
 * far it has got (DL-439 item 7): "Received by orchestrator". Each state is
 * said in words and shown with its own icon, never by colour alone. The
 * times, and every name in full, are on request, behind the one fold arrow
 * (DL-546 item 1), so the thread is not cluttered with them.
 *
 * A line reads in as few lines as the pane allows: the state's words, then
 * the first name and how many more, which go under the words where they do
 * not fit beside them. A long name is cut short there, to no fewer than its
 * first few letters, never broken a letter a line, and "and N more" goes
 * under it in a pane too narrow for both; it is said in full under the arrow.
 *
 * An item sent to no one shows nothing: it was never sent.
 */

import { More } from "@/components/ui/fold-more";
import {
  Clock01Icon,
  Tick01Icon,
  TickDouble01Icon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon, type IconSvgElement } from "@hugeicons/react";
import { type ReactElement, useId } from "react";
import { useBoardNames } from "./boardNames";
import { andMore } from "./Composer";
import {
  DELIVERY_LINE,
  DELIVERY_WORDS,
  type Delivery,
  deliveryGroups,
  deliveryOf,
  receiptAt,
  type Sent,
  sentTo,
} from "./recipients";

const ICON: Readonly<Record<Delivery, IconSvgElement>> = {
  pending: Clock01Icon,
  delivered: Tick01Icon,
  received: TickDouble01Icon,
};

/** The fewest characters of a name a delivery line keeps in view. */
const FIRST_NAME_MIN_CHARS = 10;

/**
 * How narrow a delivery line's first name may be cut: a short name whole, a
 * long one to its first letters, so the line always names someone; in a
 * line narrower than that, the whole line.
 */
function firstNameMin(name: string | undefined): string {
  const chars = Math.min([...(name ?? "")].length, FIRST_NAME_MIN_CHARS);
  return `min(${chars}ch, 100%)`;
}

/** A recorded time in the reader's own zone and words. */
function When({ at }: { at: string }): ReactElement {
  const date = new Date(at);
  // A time that does not parse is shown as recorded rather than guessed at.
  const shown = Number.isNaN(date.getTime())
    ? at
    : date.toLocaleString(undefined, {
        dateStyle: "medium",
        timeStyle: "medium",
      });
  return <time dateTime={at}>{shown}</time>;
}

export function DeliveryLine({ item }: { item: Sent }): ReactElement | null {
  const summaryId = useId();
  const { aliases } = useBoardNames();
  const groups = deliveryGroups(item, aliases);
  if (groups.length === 0) return null;
  return (
    <div data-testid="delivery">
      <More
        title="Delivery times"
        ofId={summaryId}
        summary={
          <ul
            id={summaryId}
            className="flex flex-col gap-1 text-small text-muted-foreground"
          >
            {groups.map((g) => (
              <li
                key={g.state}
                data-delivery-state={g.state}
                data-delivery-names={JSON.stringify(g.names)}
                className="flex min-w-0 items-start gap-1.5"
              >
                {/* Level with the first line of words, however many there are. */}
                <span className="flex h-4 shrink-0 items-center">
                  <HugeiconsIcon
                    icon={ICON[g.state]}
                    aria-hidden="true"
                    className="size-3.5"
                  />
                </span>
                <span className="flex min-w-0 flex-1 flex-wrap gap-x-1">
                  <span className="whitespace-nowrap">
                    {DELIVERY_LINE[g.state]}
                  </span>{" "}
                  {/* Cut short, never to nothing: the name keeps its first
                      letters, and "and N more" goes under it where both do
                      not fit on one line. */}
                  <span className="flex min-w-0 max-w-full flex-wrap gap-x-1">
                    <span
                      data-delivery-first=""
                      className="max-w-max flex-[1_1_0%] truncate"
                      style={{ minWidth: firstNameMin(g.names[0]) }}
                    >
                      {g.names[0]}
                    </span>
                    {g.names.length > 1 && (
                      <span className="whitespace-nowrap">
                        {andMore(g.names)}
                      </span>
                    )}
                  </span>
                </span>
              </li>
            ))}
          </ul>
        }
      >
        <ul className="flex flex-col gap-0.5 text-small">
          <li>
            Sent{" "}
            {item.sent_at == null ? (
              "· time not kept"
            ) : (
              <When at={item.sent_at} />
            )}
          </li>
          {sentTo(item, aliases).map((name) => {
            const delivered = receiptAt(item, name, "delivered", aliases);
            const received = receiptAt(item, name, "received", aliases);
            return (
              <li key={name} className="wrap-anywhere">
                {name}:{" "}
                {deliveryOf(item, name, aliases) === "pending" ? (
                  DELIVERY_WORDS.pending.toLowerCase()
                ) : (
                  <>
                    {delivered !== null && (
                      <>
                        delivered <When at={delivered} />
                      </>
                    )}
                    {delivered !== null && " · "}
                    {received !== null ? (
                      <>
                        received <When at={received} />
                      </>
                    ) : (
                      "not yet received"
                    )}
                  </>
                )}
              </li>
            );
          })}
        </ul>
      </More>
    </div>
  );
}
