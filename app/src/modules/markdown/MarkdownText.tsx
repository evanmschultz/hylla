import { MarkdownCode } from "@/components/ai-elements/markdown-code";
import { cn } from "@/lib/utils";
import type { ComponentProps, ReactElement } from "react";
import { defaultRemarkPlugins, Streamdown } from "streamdown";

/**
 * Complete Markdown as the app shows it: rendered once, not streamed, with
 * fenced code drawn by the app's own highlighter. The Markdown file preview
 * and the board's card text both draw through here, so the app has one way
 * to render a finished piece of Markdown (DL-464).
 *
 * Streamdown sanitizes raw HTML: no script, no event handler, no style.
 * `untrusted` text also fetches nothing: an image is shown as words, never
 * loaded, so text someone else wrote cannot make the app call out to a server.
 */

/** An image named in untrusted text, said rather than loaded. */
function UnloadedImage({ alt, src }: ComponentProps<"img">): ReactElement {
  const named = alt?.trim() || (typeof src === "string" ? src : "");
  return (
    // One line each: two images side by side would read as one.
    <span data-unloaded-image="" className="block text-muted-foreground">
      Image not loaded{named ? `: ${named}` : ""}
    </span>
  );
}

/** A paragraph as a run of text, for Markdown that sits inside a heading. */
function InlineParagraph({ children }: ComponentProps<"p">): ReactElement {
  return <span>{children}</span>;
}

/** The level of the page heading a piece of Markdown sits under. */
export type HeadingLevel = 1 | 2 | 3 | 4 | 5;

type HeadingProps = ComponentProps<"h1"> & { node?: unknown };
type HeadingTag = "h1" | "h2" | "h3" | "h4" | "h5" | "h6";
const MARKDOWN_HEADINGS: readonly HeadingTag[] = [
  "h1",
  "h2",
  "h3",
  "h4",
  "h5",
  "h6",
];

type MdNode = { type: string; depth?: number; children?: MdNode[] };

function collectHeadings(node: MdNode, into: MdNode[]): void {
  if (node.type === "heading") into.push(node);
  for (const child of node.children ?? []) collectHeadings(child, into);
}

/**
 * Lifts a piece's headings so its shallowest is `#`, keeping the steps
 * between them. A piece is placed by its own outline: one whose first
 * heading is `##` still sits one level under the page heading, never two,
 * which would skip a level for a screen reader.
 */
function fromItsOwnTop() {
  return (tree: MdNode) => {
    const headings: MdNode[] = [];
    collectHeadings(tree, headings);
    const top = Math.min(...headings.map((h) => h.depth ?? 1));
    if (!Number.isFinite(top) || top <= 1) return;
    for (const h of headings) h.depth = (h.depth ?? 1) - (top - 1);
  };
}

type RemarkPlugins = NonNullable<
  ComponentProps<typeof Streamdown>["remarkPlugins"]
>;
/** Streamdown's own remark steps, then the lift: a set list replaces them. */
const PLACED_REMARK: RemarkPlugins = [
  ...Object.values(defaultRemarkPlugins),
  fromItsOwnTop,
];

/**
 * Markdown headings set below the page heading at `under`: the piece's
 * shallowest heading one level down, the next two, and so on to `h6`. A
 * section title's size, under the panel title they sit beneath, so no heading
 * in a piece of text looks or reads as if it outranks the heading it sits
 * under. Bold, as a Markdown heading is wherever Markdown is drawn: thicker,
 * never larger (DL-598 item 3).
 */
function headingsUnder(
  under: HeadingLevel,
): Record<HeadingTag, (props: HeadingProps) => ReactElement> {
  const out = {} as Record<HeadingTag, (props: HeadingProps) => ReactElement>;
  MARKDOWN_HEADINGS.forEach((tag, depth) => {
    const Tag = `h${Math.min(6, under + 1 + depth)}` as HeadingTag;
    out[tag] = ({ node: _node, className, ...rest }) => (
      <Tag
        {...rest}
        data-markdown-heading={depth + 1}
        className={cn("mt-3 mb-1 text-section font-bold", className)}
      />
    );
  });
  return out;
}

/** A heading as a run of text, for Markdown that sits inside a heading. */
function InlineHeading({ node: _node, ...rest }: HeadingProps): ReactElement {
  return <span {...rest} />;
}
const INLINE_HEADINGS = Object.fromEntries(
  MARKDOWN_HEADINGS.map((tag) => [tag, InlineHeading]),
);

const FILE = { code: MarkdownCode };
const UNTRUSTED = { ...FILE, img: UnloadedImage };
const INLINE = { p: InlineParagraph, ...INLINE_HEADINGS };
/** By `untrusted`, then `inline`: fixed objects, so a re-render is cheap. */
const COMPONENTS = {
  trusted: { block: FILE, inline: { ...FILE, ...INLINE } },
  untrusted: { block: UNTRUSTED, inline: { ...UNTRUSTED, ...INLINE } },
};
type Components = NonNullable<ComponentProps<typeof Streamdown>["components"]>;
/** The block sets with headings placed, made once per level. */
const PLACED = new Map<string, Components>();

function componentsFor(
  untrusted: boolean,
  inline: boolean,
  under: HeadingLevel | undefined,
): Components {
  const base: Components =
    COMPONENTS[untrusted ? "untrusted" : "trusted"][
      inline ? "inline" : "block"
    ];
  if (inline || under === undefined) return base;
  const key = `${untrusted}:${under}`;
  let placed = PLACED.get(key);
  if (placed === undefined) {
    placed = { ...base, ...headingsUnder(under) };
    PLACED.set(key, placed);
  }
  return placed;
}

export function MarkdownText({
  text,
  className,
  untrusted = false,
  inline = false,
  headingUnder,
}: {
  text: string;
  className?: string;
  /** Text from anyone but the person: nothing in it is fetched. */
  untrusted?: boolean;
  /** One line inside a heading or a label: no paragraph box around it. */
  inline?: boolean;
  /**
   * The level of the page heading this text sits under; its own headings go
   * below it. Unset for a document shown on its own, whose `#` is the top.
   */
  headingUnder?: HeadingLevel;
}): ReactElement {
  const components = componentsFor(untrusted, inline, headingUnder);
  const placed = !inline && headingUnder !== undefined;
  return (
    <Streamdown
      className={cn(
        "[&>*:first-child]:mt-0 [&>*:last-child]:mb-0",
        inline && "inline [&>*]:inline",
        className,
      )}
      components={components}
      {...(placed ? { remarkPlugins: PLACED_REMARK } : {})}
      mode="static"
      parseIncompleteMarkdown={false}
    >
      {text}
    </Streamdown>
  );
}
