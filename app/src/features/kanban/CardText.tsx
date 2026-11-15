/**
 * Card text is Markdown (DL-464): agents write it so, and the person types it
 * so. Each piece (a card's body, a question, an answer, a comment, an
 * outcome) is shown rendered, and can be switched to the text as written and
 * back. It is drawn by the app's one Markdown renderer, as untrusted text:
 * nothing in it is fetched or run.
 */

import type { KanbanLink } from "@/lib/hylla";
import {
  type HeadingLevel,
  type LinkScope,
  LinksContext,
  MarkdownText,
} from "@/modules/markdown/MarkdownText";
import { MarkdownViewToggle } from "@/modules/markdown/MarkdownViewToggle";
import { isPhoneBuild } from "@/modules/settings/settingsSheet";
import {
  createContext,
  memo,
  type ReactElement,
  useContext,
  useMemo,
} from "react";

/** How one piece of card text is shown. */
export type ShownAs = "rendered" | "raw";

/**
 * How a link on the open card opens, given by the card: the same for every
 * piece of its text, which brings its own `links`.
 */
export const LinkOpenerContext = createContext<LinkScope["opener"] | null>(
  null,
);

/**
 * What Space on a link of the open card previews, given by the card; absent
 * where nothing previews (the phone, which opens by a tap).
 */
export const LinkPreviewerContext = createContext<NonNullable<
  LinkScope["previewer"]
> | null>(null);

/** Where no card opens links: each is only its words. */
const opensNothing = (): null => null;

/**
 * The card's title stays the top heading: a heading inside card text goes
 * below the heading the text sits under, so it never competes with it.
 *
 * @param inline one line inside a heading: no paragraph box, no heading
 * @param under the level of the heading the text sits under
 * @param links what this piece's text links to; a draft's opens nothing
 *
 * Drawn again only when what it is handed changes: a thread holds many, and
 * a part of the card drawn again for another reason must not draw them all.
 */
export const CardText = memo(function CardText({
  text,
  shownAs,
  inline = false,
  under,
  links,
}: {
  text: string;
  shownAs: ShownAs;
  inline?: boolean;
  under: HeadingLevel;
  links?: readonly KanbanLink[];
}): ReactElement {
  const opener = useContext(LinkOpenerContext);
  const previewer = useContext(LinkPreviewerContext);
  // Always set, so text never takes the links of an item drawn around it.
  // Where nothing opens a link, the links are still the item's, so its
  // mentions are still drawn as mentions.
  const scope = useMemo(
    () =>
      links === undefined || links.length === 0
        ? null
        : {
            links,
            opener: opener ?? opensNothing,
            ...(previewer === null ? {} : { previewer }),
          },
    [links, opener, previewer],
  );
  const Box = inline ? "span" : "div";
  return (
    <Box data-card-text={shownAs} className="[overflow-wrap:anywhere]">
      {shownAs === "raw" ? (
        <span className="whitespace-pre-wrap">{text}</span>
      ) : (
        <LinksContext.Provider value={scope}>
          <MarkdownText
            untrusted
            inline={inline}
            headingUnder={under}
            text={text}
          />
        </LinksContext.Provider>
      )}
    </Box>
  );
});

/**
 * Marks that make rendered text differ from what was written: emphasis, code,
 * links and tags, escapes, headings, quotes, lists, tables, a bare web
 * address, a line holding only `$$…$$` math, and a single line break, which
 * rendering joins into one line. Each piece of the `$$` line can match in one
 * way only: card text is anyone's, and a pattern that retries a long line
 * from every split point freezes the board while it draws.
 */
const MARKDOWN_SHOWS =
  /[*_`~[\]<>|\\&]|^\s*(#|>|[-+]\s|\d+[.)]\s)|https?:\/\/|^[^\S\r\n]*\$\$(?:[^\S\r\n]|\$(?!\$))*[^$\s](?:[^$\r\n]|\$(?!\$))*\$\$\s*$|[^\n]\n(?!\n)/m;

/**
 * Whether `text` shows any differently rendered than as written: only then
 * is there anything for the Rendered and Raw switch to switch.
 */
export function rendersDifferently(text: string): boolean {
  return MARKDOWN_SHOWS.test(text.trim());
}

/**
 * The switch between a piece's rendered and raw text.
 *
 * @param of what it switches, heard with the two choices: "comment by Ada"
 * @param compact each choice an icon named by its word, for a line with no
 *   room for the words
 */
export function ShownAsSwitch({
  shownAs,
  onChange,
  of,
  compact = false,
}: {
  shownAs: ShownAs;
  onChange: (next: ShownAs) => void;
  of: string;
  compact?: boolean;
}): ReactElement {
  return (
    <MarkdownViewToggle
      placement="inline"
      touch={isPhoneBuild()}
      compact={compact}
      mode={shownAs}
      onChange={onChange}
      label={`Show ${of} as`}
    />
  );
}
