import { MarkdownCode } from "@/components/ai-elements/markdown-code";
import type { KanbanLink } from "@/lib/hylla";
import { cn } from "@/lib/utils";
import { createMathPlugin } from "@streamdown/math";
import {
  type ComponentProps,
  createContext,
  type KeyboardEvent,
  type ReactElement,
  type ReactNode,
  useContext,
  useEffect,
  useRef,
  useState,
} from "react";
import {
  defaultRehypePlugins,
  defaultRemarkPlugins,
  Streamdown,
} from "streamdown";
import { ExternalLink } from "./ExternalLink";
import { type LinkPreview, useLinkPreviewKeys } from "./linkSpace";
import "./math.css";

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

/**
 * A display formula scrolls inside its own box when it is wider than its
 * column or taller than the cap. The cap is needed because KaTeX's `maxSize`
 * leaves a rule's raise and `\raisebox` unbounded, so one line of math could
 * otherwise push the text after it a page away. It takes focus so a keyboard
 * can scroll it too, and says what it is when focus lands on it. A box that
 * cuts its formula off says so (`math.css`): a cut with no cue reads as
 * empty space.
 */
function MathSpan({
  node,
  className,
  ...rest
}: ComponentProps<"span"> & { node?: HastNode }): ReactElement {
  const block =
    className?.split(" ").includes("katex") &&
    node?.children?.some(
      (c) => c.tagName === "math" && c.properties?.display === "block",
    );
  const ref = useRef<HTMLSpanElement>(null);
  const [overflow, setOverflow] = useState("");
  const [more, setMore] = useState("");
  useEffect(() => {
    const el = ref.current;
    if (!block || el === null) return;
    const measure = () => {
      setOverflow(
        axes(
          el.scrollWidth > el.clientWidth,
          el.scrollHeight > el.clientHeight,
        ),
      );
      // One pixel of slack: a scroll position can stop a fraction short.
      setMore(
        axes(
          el.scrollLeft + el.clientWidth < el.scrollWidth - 1,
          el.scrollTop + el.clientHeight < el.scrollHeight - 1,
        ),
      );
    };
    measure();
    el.addEventListener("scroll", measure, { passive: true });
    // The column, the text size or the zoom can change what fits.
    const resized =
      typeof ResizeObserver === "undefined"
        ? null
        : new ResizeObserver(measure);
    resized?.observe(el);
    return () => {
      el.removeEventListener("scroll", measure);
      resized?.disconnect();
    };
  }, [block]);
  if (!block) return <span {...rest} className={className} />;
  return (
    // biome-ignore lint/a11y/useSemanticElements: a fieldset groups form controls; this groups one formula
    <span
      {...rest}
      ref={ref}
      data-math-block=""
      data-overflow={overflow}
      data-more={more}
      className={cn(
        className,
        "my-2 block max-h-80 overflow-auto rounded-sm py-1 focus-visible:outline-2 focus-visible:outline-ring",
      )}
      role="group"
      aria-label="Formula"
      // biome-ignore lint/a11y/noNoninteractiveTabindex: a scrolling region must take keyboard focus to scroll
      tabIndex={0}
      onKeyDown={scrollByKey}
    />
  );
}

/** The axes that hold, as a list a CSS `~=` selector reads: "", "x", "y" or "x y". */
function axes(x: boolean, y: boolean): string {
  return [x && "x", y && "y"].filter(Boolean).join(" ");
}

/** How far one arrow press moves a wide or tall formula, in CSS pixels. */
const MATH_KEY_STEP = 40;

/**
 * Arrow keys, Home and End scroll a focused formula that does not fit its
 * box. WebKit does not reliably scroll a focused element by its arrow keys,
 * so the formula does it itself rather than rely on the engine. A key the
 * formula cannot use is left to the page, so it still scrolls past it.
 */
function scrollByKey(e: KeyboardEvent<HTMLElement>): void {
  if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
  const el = e.currentTarget;
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    if (el.scrollHeight <= el.clientHeight) return;
    e.preventDefault();
    el.scrollTop += e.key === "ArrowDown" ? MATH_KEY_STEP : -MATH_KEY_STEP;
    return;
  }
  const left =
    e.key === "ArrowRight"
      ? el.scrollLeft + MATH_KEY_STEP
      : e.key === "ArrowLeft"
        ? el.scrollLeft - MATH_KEY_STEP
        : e.key === "Home"
          ? 0
          : e.key === "End"
            ? el.scrollWidth
            : null;
  if (left === null || el.scrollWidth <= el.clientWidth) return;
  e.preventDefault();
  el.scrollLeft = left;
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
// `maxSize` (in em) stops a rule or a space from covering the page around it,
// which KaTeX names as the risk of untrusted sizes. MathML alone: the platform
// draws it with its own math font, while KaTeX's HTML layout needs KaTeX's
// font files, and Hylla ships no fonts (DL-729).
const katex = math.rehypePlugin;
if (!Array.isArray(katex))
  throw new Error("The math add-on must expose KaTeX options");
math.rehypePlugin = [
  katex[0],
  { ...katex[1], trust: false, maxSize: 10, output: "mathml" },
];
const MATH_PLUGINS = { math };

/**
 * A fence labelled `math` stays code: math is drawn only from `$$` blocks,
 * and KaTeX's rehype step would otherwise draw this fence as a formula too.
 * A writer who fences math wants its source shown.
 */
function keepMathFences() {
  return (tree: MdNode) => {
    const visit = (node: MdNode & { lang?: string | null }): void => {
      if (node.type === "code" && node.lang === "math") node.lang = "latex";
      for (const child of node.children ?? []) visit(child);
    };
    visit(tree);
  };
}

type MathNode = MdNode & {
  value?: string;
  position?: { start: { offset?: number }; end: { offset?: number } };
  data?: Record<string, unknown>;
};

/** The source of `node` as written, so math left as text reads unchanged. */
function asWritten(node: MathNode, source: string): MathNode {
  const from = node.position?.start.offset;
  const to = node.position?.end.offset;
  const value =
    from === undefined || to === undefined
      ? `$$${node.value ?? ""}$$`
      : source.slice(from, to);
  return { type: "text", value };
}

/**
 * Math is a block, never part of a line: `$$…$$` inside a sentence stays its
 * own words, so prices and pasted shell text are never drawn as formulas.
 * With `lone`, a paragraph holding only `$$…$$` becomes a display block, as
 * many writers put a one-line formula; without it (text inside a heading or a
 * label) every `$$…$$` stays as written.
 */
function dollarMath(lone: boolean) {
  return (tree: MdNode, file: { value?: unknown }) => {
    const source = String(file.value ?? "");
    const visit = (node: MathNode): void => {
      const kids = (node.children ?? []) as MathNode[];
      node.children = kids.map((child) => {
        // A blank formula would draw nothing and hide what was written; a
        // heading or a label has no room for a block.
        if (child.type === "math" && (!lone || !child.value?.trim())) {
          return { type: "paragraph", children: [asWritten(child, source)] };
        }
        if (child.type === "paragraph" && lone) {
          const shown = (child.children ?? []) as MathNode[];
          const words = shown.filter(
            (k) => !(k.type === "text" && !k.value?.trim()),
          );
          const only = words.length === 1 ? words[0] : undefined;
          if (only?.type === "inlineMath" && only.value?.trim()) {
            const value = only.value ?? "";
            return {
              type: "math",
              value,
              data: {
                hName: "pre",
                hChildren: [
                  {
                    type: "element",
                    tagName: "code",
                    properties: {
                      className: ["language-math", "math-display"],
                    },
                    children: [{ type: "text", value }],
                  },
                ],
              },
            } as MathNode;
          }
        }
        if (child.type === "inlineMath") return asWritten(child, source);
        visit(child);
        return child;
      });
    };
    visit(tree as MathNode);
  };
}
/** Lone `$$…$$` lines are blocks. */
function dollarMathBlocks() {
  return dollarMath(true);
}
/** For one line inside a heading or a label: no block can sit there. */
function dollarMathAsWritten() {
  return dollarMath(false);
}
// Streamdown caches its processor by each plugin's name: keep these names
// whatever a minifier calls the functions.
for (const [fn, name] of [
  [keepMathFences, "keepMathFences"],
  [dollarMathBlocks, "dollarMathBlocks"],
  [dollarMathAsWritten, "dollarMathAsWritten"],
] as const) {
  Object.defineProperty(fn, "name", { value: name });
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
/** Streamdown's own remark steps, then ours: a set list replaces them. */
const OWN_REMARK: RemarkPlugins = [
  ...Object.values(defaultRemarkPlugins),
  keepMathFences,
];
const REMARK: RemarkPlugins = [...OWN_REMARK, dollarMathBlocks];
const PLACED_REMARK: RemarkPlugins = [...REMARK, fromItsOwnTop];
const INLINE_REMARK: RemarkPlugins = [...OWN_REMARK, dollarMathAsWritten];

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
 * A mention's look (DL-681 item 1): bold with the theme's tint and no
 * underline, so it never reads as a link. Only a person link the item holds
 * is drawn so; an `@` typed in the text is only words, whatever follows it.
 */
const AT_LOOK = "rounded-sm bg-accent px-0.5 font-bold text-foreground";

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

/** The classes KaTeX's rehype step draws as math. */
const MATH_CLASSES = new Set(["language-math", "math-inline", "math-display"]);

/**
 * Math is drawn only where Markdown makes it: `pre > code.language-math`,
 * which becomes a clipped formula block. Raw HTML can carry the same classes
 * anywhere; drawn there, math sits in a line with no box to hold it, and a
 * `\raisebox` paints it over the text around it. It runs after sanitize, on
 * the classes raw HTML is left with.
 */
export function rehypeMathOnlyInBlocks() {
  return stripMath(true);
}
Object.defineProperty(rehypeMathOnlyInBlocks, "name", {
  value: "rehypeMathOnlyInBlocks",
});

/**
 * No math at all, for one line inside a heading or a label: a formula block
 * there would be a focus stop inside a heading, and drawn as part of the
 * line it loses its height cap.
 */
export function rehypeNoMath() {
  return stripMath(false);
}
Object.defineProperty(rehypeNoMath, "name", { value: "rehypeNoMath" });

function stripMath(keepBlocks: boolean) {
  const visit = (node: HastNode, parent: HastNode | null): void => {
    const classes = node.properties?.className;
    if (node.type === "element" && Array.isArray(classes)) {
      const block =
        keepBlocks &&
        node.tagName === "code" &&
        parent?.tagName === "pre" &&
        classes.includes("language-math");
      if (!block && classes.some((c) => MATH_CLASSES.has(String(c)))) {
        (node.properties as Record<string, unknown>).className = classes.filter(
          (c) => !MATH_CLASSES.has(String(c)),
        );
      }
    }
    for (const child of node.children ?? []) visit(child, node);
  };
  return (tree: HastNode) => visit(tree, null);
}

type RehypePlugins = NonNullable<
  ComponentProps<typeof Streamdown>["rehypePlugins"]
>;
/** Streamdown's own steps in their order, with ours after sanitize and before harden. */
const REHYPE: RehypePlugins = [
  defaultRehypePlugins.raw,
  defaultRehypePlugins.sanitize,
  rehypeMathOnlyInBlocks,
  rehypeHyllaRefs,
  defaultRehypePlugins.harden,
];
const INLINE_REHYPE: RehypePlugins = REHYPE.map((step) =>
  step === rehypeMathOnlyInBlocks ? rehypeNoMath : step,
);

/** The underlined link look the card's own in-card links use. */
export const LINK_LOOK =
  "rounded-sm text-primary underline underline-offset-2 focus-visible:outline-2 focus-visible:outline-ring";

/**
 * A Hylla link: a link where its item names the key and it opens something
 * here; else only its words, with no role, no press and no focus. Pressed or
 * Return, it opens; a linked file previews on Space (`linkSpace.ts`). A
 * person link is a mention, drawn in the at-look and opening nothing; it
 * keeps its key, which with the item says where the mention is.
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
  const mention = link?.target.kind === "person" ? link.target : null;
  const open =
    link === undefined || mention !== null
      ? null
      : (scope?.opener(link) ?? null);
  const preview =
    link === undefined || open === null
      ? null
      : (scope?.previewer?.(link) ?? null);
  const keys = useLinkPreviewKeys(preview);
  if (mention !== null) {
    return (
      <strong
        data-at-name={mention.name ?? ""}
        data-ref-key={key}
        className={AT_LOOK}
      >
        {children}
      </strong>
    );
  }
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
  a: ExternalLink,
  code: MarkdownCode,
  "hylla-ref": HyllaRef,
  span: MathSpan,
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
        "min-w-0 [&>*:first-child]:mt-0 [&>*:last-child]:mb-0",
        inline && "inline [&>*]:inline",
        className,
      )}
      components={components}
      plugins={MATH_PLUGINS}
      remarkPlugins={inline ? INLINE_REMARK : placed ? PLACED_REMARK : REMARK}
      rehypePlugins={inline ? INLINE_REHYPE : REHYPE}
      mode="static"
      parseIncompleteMarkdown={false}
    >
      {text}
    </Streamdown>
  );
}
