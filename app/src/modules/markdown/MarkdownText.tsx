import { MarkdownCode } from "@/components/ai-elements/markdown-code";
import type { KanbanLink } from "@/lib/hylla";
import { cn } from "@/lib/utils";
import { createMathPlugin } from "@streamdown/math";
import "katex/dist/katex.min.css";
import {
  type ComponentProps,
  createContext,
  type ReactElement,
  type ReactNode,
  useContext,
} from "react";
import {
  defaultRehypePlugins,
  defaultRemarkPlugins,
  Streamdown,
} from "streamdown";
import { type LinkPreview, useLinkPreviewKeys } from "./linkSpace";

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

const math = createMathPlugin({ singleDollarTextMath: false });
// The add-on exposes its rehype tuple but no trust option. Never allow math
// to fetch images, make links, or add arbitrary HTML, even in a trusted file.
const katex = math.rehypePlugin;
if (!Array.isArray(katex))
  throw new Error("The math add-on must expose KaTeX options");
math.rehypePlugin = [katex[0], { ...katex[1], trust: false }];
const MATH_PLUGINS = { math };

/** Fences are always code here, including a fence labelled `math`. */
function keepMathFences() {
  return (tree: MdNode) => {
    const visit = (node: MdNode & { lang?: string | null }): void => {
      if (node.type === "code" && node.lang === "math") node.lang = "latex";
      for (const child of node.children ?? []) visit(child);
    };
    visit(tree);
  };
}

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
const REMARK: RemarkPlugins = [
  ...Object.values(defaultRemarkPlugins),
  keepMathFences,
];
const PLACED_REMARK: RemarkPlugins = [...REMARK, fromItsOwnTop];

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

/**
 * The links of the one item whose text is drawn, and how each opens. Absent
 * where the text belongs to no item (a file, a draft not sent yet), so a
 * Hylla link there is only its words.
 */
export interface LinkScope {
  links: readonly KanbanLink[];
  /** What pressing `link` does, or `null` when it opens nothing here. */
  opener: (link: KanbanLink) => ((from: HTMLElement) => void) | null;
  /**
   * What Space on `link` previews, or `null` when it previews nothing here
   * (a card, a comment, a device with no Space preview). Absent: none do.
   */
  previewer?: (link: KanbanLink) => LinkPreview | null;
}

export const LinksContext = createContext<LinkScope | null>(null);

/** Exactly what the app writes for a Hylla link; nothing near it counts. */
const HYLLA_REF = /^\.\/ref\/([A-Za-z0-9_-]{1,64})$/;

type HastNode = {
  type: string;
  tagName?: string;
  properties?: Record<string, unknown>;
  children?: HastNode[];
  value?: string;
};

/**
 * Whether a name is on the card the text is drawn in. Absent where the text
 * is on no card (a file), so no at-sign name there is marked.
 */
export const AtNamesContext = createContext<((name: string) => boolean) | null>(
  null,
);

/**
 * `@name` in the board's name characters, after a start or a character no
 * name or address holds, so `dev@host.io` is no tag.
 */
const AT_NAME = /(^|[^A-Za-z0-9._@-])@([a-z0-9][a-z0-9._-]*)/g;
/** Text a person reads as code, a link or a tag already: never marked. */
const NOT_TAGGED = new Set(["a", "code", "pre", "hylla-ref", "hylla-at"]);

/** `value` with each `@name` in it as its own `hylla-at`. */
function splitAtNames(value: string): HastNode[] {
  const out: HastNode[] = [];
  let from = 0;
  for (const m of value.matchAll(AT_NAME)) {
    // A sentence's own stop or dash after a name is the sentence's.
    const name = (m[2] ?? "").replace(/[._-]+$/, "");
    if (name === "") continue;
    const at = (m.index ?? 0) + (m[1] ?? "").length;
    if (at > from) out.push({ type: "text", value: value.slice(from, at) });
    out.push({
      type: "element",
      tagName: "hylla-at",
      properties: { dataName: name },
      children: [{ type: "text", value: `@${name}` }],
    });
    from = at + 1 + name.length;
  }
  if (out.length === 0) return [{ type: "text", value }];
  if (from < value.length) out.push({ type: "text", value: value.slice(from) });
  return out;
}

/**
 * Marks each `@name` in the text as `hylla-at`; whether it is drawn as on the
 * card is decided as it is drawn, from `AtNamesContext`, so it follows the
 * card as people join it and nothing about it is stored. After sanitize, so
 * raw HTML cannot make one; one module-level function with no options, as
 * {@link rehypeHyllaRefs} is.
 */
export function rehypeAtNames() {
  const visit = (node: HastNode): void => {
    if (node.type === "element" && NOT_TAGGED.has(node.tagName ?? "")) return;
    if (node.children === undefined) return;
    node.children = node.children.flatMap((child) => {
      if (child.type === "text") return splitAtNames(child.value ?? "");
      visit(child);
      return [child];
    });
  };
  return visit;
}
Object.defineProperty(rehypeAtNames, "name", { value: "rehypeAtNames" });

/** Bold with the theme's tint and no underline, so it never reads as a link. */
const AT_LOOK = "rounded-sm bg-accent px-0.5 font-bold text-foreground";

/** An at-sign name: marked when its name is on the card, else only words. */
function HyllaAt({
  children,
  "data-name": name,
}: {
  children?: ReactNode;
  "data-name"?: string;
}): ReactElement {
  const onCard = useContext(AtNamesContext);
  if (onCard === null || name === undefined || !onCard(name)) {
    return <>{children}</>;
  }
  return (
    <strong data-at-name={name} className={AT_LOOK}>
      {children}
    </strong>
  );
}

/**
 * Turns each `a` whose href is exactly `./ref/<key>` into `hylla-ref`, kept
 * with its label and its key only. It runs after sanitize, so raw HTML in the
 * text cannot make one, and before harden, which rewrites `./ref/…` to a
 * root path. One module-level function with no options: Streamdown caches
 * its processor by each plugin's name and options, so per-item data goes
 * through `LinksContext`, never here.
 */
export function rehypeHyllaRefs() {
  const visit = (node: HastNode): void => {
    if (node.type === "element" && node.tagName === "a") {
      const href = node.properties?.href;
      const key = typeof href === "string" ? HYLLA_REF.exec(href)?.[1] : null;
      if (key != null) {
        node.tagName = "hylla-ref";
        node.properties = { dataRefKey: key };
      }
    }
    for (const child of node.children ?? []) visit(child);
  };
  return visit;
}
// Its own name in the cache key, not whatever a minifier calls it.
Object.defineProperty(rehypeHyllaRefs, "name", { value: "rehypeHyllaRefs" });

type RehypePlugins = NonNullable<
  ComponentProps<typeof Streamdown>["rehypePlugins"]
>;
/** Streamdown's own steps in their order, with ours after sanitize and before harden. */
const REHYPE: RehypePlugins = [
  defaultRehypePlugins.raw,
  defaultRehypePlugins.sanitize,
  rehypeHyllaRefs,
  rehypeAtNames,
  defaultRehypePlugins.harden,
];

/** The underlined link look the card's own in-card links use. */
const LINK_LOOK =
  "rounded-sm text-primary underline underline-offset-2 focus-visible:outline-2 focus-visible:outline-ring";

/**
 * A Hylla link: a link where its item names the key and it opens something
 * here; else only its words, with no role, no press and no focus. Pressed or
 * Return, it opens; a linked file previews on Space (`linkSpace.ts`).
 */
function HyllaRef({
  children,
  "data-ref-key": key,
}: {
  children?: ReactNode;
  "data-ref-key"?: string;
}): ReactElement {
  const scope = useContext(LinksContext);
  const link = scope?.links.find((l) => l.key === key);
  const open = link === undefined ? null : (scope?.opener(link) ?? null);
  const preview =
    link === undefined || open === null
      ? null
      : (scope?.previewer?.(link) ?? null);
  const keys = useLinkPreviewKeys(preview);
  if (open === null) return <span data-hylla-ref-inert="">{children}</span>;
  return (
    <a
      {...keys}
      href={`#${key}`}
      data-hylla-ref={link?.target.kind}
      className={LINK_LOOK}
      onClick={(e) => {
        e.preventDefault();
        open(e.currentTarget);
      }}
    >
      {children}
    </a>
  );
}

const FILE = {
  code: MarkdownCode,
  "hylla-ref": HyllaRef,
  "hylla-at": HyllaAt,
};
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
        "min-w-0 [&>*:first-child]:mt-0 [&>*:last-child]:mb-0 [&_.katex-display]:overflow-x-auto [&_.katex-display]:overflow-y-hidden",
        inline && "inline [&>*]:inline",
        className,
      )}
      components={components}
      plugins={MATH_PLUGINS}
      remarkPlugins={placed ? PLACED_REMARK : REMARK}
      rehypePlugins={REHYPE}
      mode="static"
      parseIncompleteMarkdown={false}
    >
      {text}
    </Streamdown>
  );
}
