/**
 * The row under an item that lists everything it links (DL-644, C5.6), and
 * the card's one ask of whether its linked files changed since (C6).
 *
 * A link's meaning is the item's `links`, never its words (DL-650), so the
 * row names each target from the board as read: a file by its name and
 * lines, a card by its title, a comment by who wrote it where. A person is
 * not a link: their name beside a person mark, with nothing to press.
 */

import { failedOnLink } from "@/lib/boardReader";
import type {
  HyllaClient,
  KanbanAttachment,
  KanbanCard,
  KanbanFreeCard,
  KanbanLink,
  KanbanLinkFileStatus,
} from "@/lib/hylla";
import type { LinkedWhat } from "@/lib/questionLink";
import {
  type LinkPreview,
  useLinkPreviewKeys,
} from "@/modules/markdown/linkSpace";
import {
  Alert02Icon,
  Comment01Icon,
  File01Icon,
  Note01Icon,
  UserIcon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import {
  createContext,
  memo,
  type ReactElement,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { cardAttachments, linkTargetName, linkTargetWhat } from "./board";
import { LinkOpenerContext, LinkPreviewerContext } from "./CardText";

type AnyCard = KanbanCard | KanbanFreeCard;

/** What the open card gives each of its link rows. */
export interface LinkRowHost {
  card: AnyCard;
  /** Every card the board holds, to name a link to another card by. */
  board: readonly AnyCard[];
  status: LinkStatusView;
}

export const LinkRowContext = createContext<LinkRowHost | null>(null);

/** What the desktop last said of the card's linked files. */
export type LinkStatusView =
  /** Nothing asked: no file linked, or the answer is on its way. */
  | { kind: "none" }
  | { kind: "ready"; files: ReadonlyMap<string, KanbanLinkFileStatus> }
  /** The computer cannot be reached from this device. */
  | { kind: "offline" }
  | { kind: "failed" };

const NOTHING_ASKED: LinkStatusView = { kind: "none" };

/** Whether anything on `card` links a file. */
function linksAFile(card: AnyCard): boolean {
  const holders: { links?: KanbanLink[] }[] = [
    "links" in card ? card : {},
    ...card.comments,
    ...card.outcomes,
    ...card.questions.flatMap((q) => [q, ...q.answers]),
  ];
  return holders.some((h) => h.links?.some((l) => l.target.kind === "file"));
}

/**
 * Whether each file linked on `card` changed since its link: ONE ask for the
 * whole card when it opens, and again only when the board says the card
 * changed (its `touched_seq`), never per draw. A card that links no file
 * asks nothing.
 */
export function useLinkStatus(
  client: HyllaClient,
  card: AnyCard | null,
): LinkStatusView {
  const id = card?.id ?? null;
  const seq = card === null ? null : (card.touched_seq ?? card.updated_seq);
  const key =
    card === null || !linksAFile(card) ? null : `${card.id}\u0000${seq}`;
  const [answer, setAnswer] = useState<{
    key: string;
    view: LinkStatusView;
  } | null>(null);
  // Held across a remount of the same view, so a draw twice over asks once.
  const asked = useRef<string | null>(null);
  useEffect(() => {
    if (key === null || id === null || asked.current === key) return;
    asked.current = key;
    client.linkStatus(id).then(
      (status) => {
        if (asked.current !== key) return;
        const files = new Map(status.files.map((f) => [f.attachment_id, f]));
        setAnswer({ key, view: { kind: "ready", files } });
      },
      (e: unknown) => {
        if (asked.current !== key) return;
        if (!failedOnLink(e)) {
          console.warn(
            `links: whether the files on ${id} changed could not be read: ${e instanceof Error ? e.message : String(e)}`,
          );
        }
        setAnswer({
          key,
          view: failedOnLink(e) ? { kind: "offline" } : { kind: "failed" },
        });
      },
    );
  }, [client, id, key]);
  // The last answer for this card stands until the next one lands.
  if (answer === null || id === null || key === null) return NOTHING_ASKED;
  return answer.key.startsWith(`${id}\u0000`) ? answer.view : NOTHING_ASKED;
}

/** What is said beside a linked file, or `null` for nothing to say. */
function fileNote(
  status: LinkStatusView,
  attachmentId: string,
): { words: string; warn: boolean } | null {
  switch (status.kind) {
    case "none":
      return null;
    case "offline":
      return { words: "Can't check while offline", warn: false };
    case "failed":
      return { words: "Can't check for changes now", warn: false };
    case "ready": {
      const changed = status.files.get(attachmentId)?.changed;
      switch (changed?.state) {
        case "edited":
          return { words: "Changed since this link", warn: true };
        case "gone":
          return { words: "Moved or deleted since this link", warn: true };
        case "unknown":
          return {
            words:
              changed.reason === "branch_gone"
                ? "Can't check for changes: its branch is gone"
                : "Can't check for changes: the repository can't be read",
            warn: false,
          };
        default:
          return null;
      }
    }
  }
}

/** The chip look the card's own file controls use. */
const CHIP =
  "flex min-h-11 max-w-full items-center gap-2 rounded-md border px-2 py-1 text-left text-label hover:bg-accent focus-visible:outline-2 focus-visible:outline-ring";

/** A link's own words; only something that opens is underlined. */
const UNDERLINED =
  "min-w-0 underline underline-offset-2 [overflow-wrap:break-word]";
/**
 * A name not to press. Names wrap between words and are never cut short: a
 * narrow panel would leave a word or two of a title, and the reader could not
 * tell links apart. A word breaks only when it is wider than the panel.
 */
const WORDS = "min-w-0 [overflow-wrap:break-word]";

function Mark({ icon }: { icon: typeof File01Icon }): ReactElement {
  return (
    <HugeiconsIcon
      icon={icon}
      size={16}
      strokeWidth={2}
      aria-hidden="true"
      className="shrink-0"
    />
  );
}

/**
 * Where a row keeps a keyboard reader when the link they are on stops being
 * one: its target left the board, so the link turns to words under them.
 */
interface RowPlace {
  /** The key of the link that held focus as it went. */
  lost: { current: string | null };
  /** Puts focus on the row's list and says `words` politely. */
  keep: (words: string) => void;
}

/**
 * A link in the row: pressed, it opens as the same link in the words does,
 * and a linked file previews on Space as it does there.
 */
function RowLink({
  open,
  preview = null,
  linkKey,
  place,
  children,
}: {
  open: (from: HTMLElement) => void;
  preview?: LinkPreview | null;
  linkKey: string;
  place: RowPlace;
  children: ReactNode;
}): ReactElement {
  const self = useRef<HTMLAnchorElement | null>(null);
  const { ref: keysRef, ...keys } = useLinkPreviewKeys(preview);
  // One ref for both, kept across draws so a hovered link stays hovered.
  const ref = useCallback(
    (el: HTMLAnchorElement | null) => {
      self.current = el;
      return keysRef(el);
    },
    [keysRef],
  );
  // Runs before the link leaves the page, while focus can still be seen on
  // it; once it is gone the browser has already dropped focus to the body.
  useLayoutEffect(
    () => () => {
      if (self.current !== null && document.activeElement === self.current) {
        place.lost.current = linkKey;
      }
    },
    [place, linkKey],
  );
  return (
    <a
      {...keys}
      ref={ref}
      href={`#${linkKey}`}
      className={CHIP}
      onClick={(e) => {
        e.preventDefault();
        open(e.currentTarget);
      }}
    >
      {children}
    </a>
  );
}

function FileEntry({
  link,
  file,
  lines,
  open,
  status,
  place,
}: {
  link: KanbanLink;
  file: KanbanAttachment | undefined;
  lines: { start: number; end: number } | undefined;
  open: ((from: HTMLElement) => void) | null;
  status: LinkStatusView;
  place: RowPlace;
}): ReactElement {
  const previewer = useContext(LinkPreviewerContext);
  const preview = open === null ? null : (previewer?.(link) ?? null);
  const name = (
    <>
      <Mark icon={File01Icon} />
      {/* The name and its lines wrap beside the mark, lines under the name
        when the row is narrow, so the mark never sits on a line alone. */}
      <span className="flex min-w-0 flex-wrap items-center gap-x-2">
        <span className={open === null ? WORDS : UNDERLINED}>
          {file?.file_name ?? "A file not on this card"}
        </span>
        {lines !== undefined && (
          <>
            <span
              aria-hidden="true"
              className="whitespace-nowrap font-bold font-mono"
            >
              L{lines.start}–{lines.end}
            </span>
            <span className="sr-only">
              lines {lines.start} to {lines.end}
            </span>
          </>
        )}
      </span>
    </>
  );
  const note = file === undefined ? null : fileNote(status, file.attachment_id);
  return (
    <li className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
      {open === null ? (
        <span className="flex min-w-0 items-center gap-2 text-label">
          {name}
        </span>
      ) : (
        <RowLink open={open} preview={preview} linkKey={link.key} place={place}>
          {name}
        </RowLink>
      )}
      {note !== null && (
        <span className="flex items-center gap-1 text-small text-muted-foreground">
          {note.warn && <Mark icon={Alert02Icon} />}
          {note.words}
        </span>
      )}
    </li>
  );
}

/**
 * Every link `links` holds, under the item they belong to, named for screen
 * readers by what the item is: "Links in this comment". An item with no
 * links reads nothing of the card, so a change to the card does not draw it;
 * nor does a part of the card drawn again for another reason.
 */
export const LinkRow = memo(function LinkRow({
  links,
  of,
}: {
  links: readonly KanbanLink[] | undefined;
  /** What the item is, in a word: "card", "comment", "reply". */
  of: string;
}): ReactElement | null {
  if (links === undefined || links.length === 0) return null;
  return <Links links={links} of={of} />;
});

function Links({
  links,
  of,
}: {
  links: readonly KanbanLink[];
  of: string;
}): ReactElement | null {
  const host = useContext(LinkRowContext);
  const list = useRef<HTMLUListElement | null>(null);
  const [said, setSaid] = useState("");
  const [place] = useState<RowPlace>(() => ({
    lost: { current: null },
    keep: (words) => {
      list.current?.focus();
      setSaid(words);
    },
  }));
  // A link that went for any other reason (its item edited, the card closed)
  // leaves no claim behind for a later commit to act on.
  useLayoutEffect(() => {
    place.lost.current = null;
  });
  if (host === null) return null;
  return (
    <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 border-t pt-2">
      <span aria-hidden="true" className="text-small text-muted-foreground">
        Links
      </span>
      <ul
        ref={list}
        aria-label={`Links in this ${of}`}
        // Focus lands here, never on the page, when the link a reader is on
        // turns to words.
        tabIndex={-1}
        className="flex min-w-0 flex-wrap items-center gap-2 rounded-md focus-visible:outline-2 focus-visible:outline-ring"
      >
        {links.map((link) => (
          <LinkEntry key={link.key} link={link} host={host} place={place} />
        ))}
      </ul>
      <p aria-live="polite" className="sr-only">
        {said}
      </p>
    </div>
  );
}

/** "A question not on the board": a link's target the board does not show. */
function notOnBoard(what: LinkedWhat): string {
  return `${what === "outcome" ? "An" : "A"} ${what} not on the board`;
}

/** One link in the row, as its target says it is drawn. */
function LinkEntry({
  link,
  host,
  place,
}: {
  link: KanbanLink;
  host: LinkRowHost;
  place: RowPlace;
}): ReactElement {
  const opener = useContext(LinkOpenerContext);
  const target = link.target;
  const open = opener?.(link) ?? null;
  const named =
    target.kind === "card" || target.kind === "comment"
      ? linkTargetName(target, host.card, host.board)
      : null;
  // Not on the board: nothing to go to, so nothing to press (C5.6).
  const shown = target.kind === "file" || named !== null ? open : null;
  const gone =
    target.kind === "file"
      ? "That file is no longer on this card."
      : target.kind === "person" || target.kind === "unseen"
        ? null
        : `That ${linkTargetWhat(target)} left the board.`;
  useLayoutEffect(() => {
    if (shown !== null || gone === null || place.lost.current !== link.key) {
      return;
    }
    place.lost.current = null;
    place.keep(gone);
  }, [shown, gone, place, link.key]);
  switch (target.kind) {
    case "file":
      return (
        <FileEntry
          link={link}
          file={cardAttachments(host.card).find(
            (f) => f.attachment_id === target.attachment_id,
          )}
          lines={target.lines}
          open={shown}
          status={host.status}
          place={place}
        />
      );
    case "card":
    case "comment": {
      const words = (
        <>
          <Mark icon={target.kind === "card" ? Note01Icon : Comment01Icon} />
          <span className={shown === null ? WORDS : UNDERLINED}>
            {named ?? notOnBoard(linkTargetWhat(target))}
          </span>
        </>
      );
      return (
        <li className="flex min-w-0">
          {shown === null ? (
            <span className="flex min-w-0 items-center gap-2 text-label">
              {words}
            </span>
          ) : (
            <RowLink open={shown} linkKey={link.key} place={place}>
              {words}
            </RowLink>
          )}
        </li>
      );
    }
    case "person":
      return (
        <li className="flex items-center gap-1 font-bold text-label">
          <Mark icon={UserIcon} />
          {target.name ?? "Someone with no name on this board"}
        </li>
      );
    case "unseen":
      // The link is there; nothing of what it points at is said.
      return (
        <li className="flex items-center gap-2 text-label">
          <span className={WORDS}>A link you cannot open</span>
        </li>
      );
  }
}
