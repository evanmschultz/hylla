/**
 * What a reply, comment or outcome holds under its first line: its text,
 * links, files and delivery line, folded away with that line's arrow.
 */

import type { KanbanEntry } from "@/lib/hylla";
import type { HeadingLevel } from "@/modules/markdown/MarkdownText";
import { type ReactElement, useState } from "react";
import { AttachmentList } from "./Attachments";
import { CardText, type ShownAs } from "./CardText";
import { DeliveryLine } from "./Delivery";
import { LinkRow } from "./LinkRow";

/**
 * The text, links and delivery line are drawn from the first unfold on: a
 * long thread opens with most of it folded, and its Markdown is never drawn
 * for nothing. Once drawn they stay, so folding keeps what was opened in
 * them, as the delivery times. The files are always drawn: the phone lists
 * every file on the card, folded or not.
 *
 * @param id the element the first line's arrow names
 * @param kind what it is, in a word: "reply", "comment"
 */
export function EntryBody({
  id,
  folded,
  entry,
  kind,
  shownAs,
  under,
}: {
  id: string;
  folded: boolean;
  entry: KanbanEntry;
  kind: string;
  shownAs: ShownAs;
  under: HeadingLevel;
}): ReactElement {
  const [drawn, setDrawn] = useState(!folded);
  if (!folded && !drawn) setDrawn(true);
  return (
    <div id={id} hidden={folded} className="flex flex-col gap-1.5 pr-2 pb-1.5">
      {drawn && (
        <CardText
          text={entry.body}
          shownAs={shownAs}
          under={under}
          links={entry.links}
        />
      )}
      {drawn && <LinkRow links={entry.links} of={kind} />}
      <AttachmentList attachments={entry.attachments} />
      {drawn && <DeliveryLine item={entry} />}
    </div>
  );
}
