/**
 * Just enough Markdown for PLANNING.md: headings, bullets, numbered items,
 * quotes, tables as plain rows, code fences, and inline code, bold and links.
 * Builds React nodes, never HTML strings, so file text can never run as markup.
 * A `#id` link to a node in the plan becomes a button that goes to it, and so
 * does a `FILE.md#id` link into another md the page can show.
 */

import type { ReactNode } from "react";

/** Inline code, bold, a link, italic, a picture. Exported so a title is never cut inside one. */
export const INLINE = /(`[^`]+`)|(\*\*[^*]+\*\*)|(\[[^\]]+\]\([^)\s]+\))|(\*[^*\s][^*]*\*)|(!\[[^\]]*\]\([^)\s]+\))/g;

/** `PLANNING.md#b4`: a node in an md beside this one. */
export const FILE_LINK = /^[A-Za-z0-9][A-Za-z0-9._-]*\.md#\S+$/;

/** A picture the server shows: the types `/api/file` serves. */
export const IMAGE_PATH = /\.(png|jpe?g|gif|webp)$/i;

/** What a link may go to: an anchor in the same md, or `FILE.md#anchor`, and how a picture it names is shown. */
export interface Known {
  has(target: string): boolean;
  /** The URL that serves a picture the md links to by a path beside it; null when it cannot be served. */
  asset?(path: string): string | null;
  /** Shows a picture large, over the page. */
  openImage?(url: string, label: string): void;
}

function Picture({ label, path, known, thumb }: { label: string; path: string; known?: Known; thumb: boolean }): ReactNode {
  const url = known?.asset?.(path) ?? null;
  if (url === null) {
    return (
      <span className="font-medium" title={path}>
        {label}
      </span>
    );
  }
  const file = path.split("/").pop() ?? path;
  const open = () => known?.openImage?.(url, label ? `${label} · ${file}` : file);
  return (
    <button
      type="button"
      title={path}
      onClick={open}
      aria-label={`Show the picture: ${label || path}`}
      className="rounded font-medium text-chain underline underline-offset-2 hover:no-underline focus-visible:outline-2 focus-visible:outline-ring"
    >
      {thumb ? (
        <img src={url} alt={label} loading="lazy" className="my-1 max-h-40 max-w-full rounded-lg border object-contain" />
      ) : (
        <>🖼 {label}</>
      )}
    </button>
  );
}

export function Inline({
  text,
  onGo,
  known,
}: {
  text: string;
  onGo?: (id: string) => void;
  known?: Known;
}): ReactNode {
  const out: ReactNode[] = [];
  let last = 0;
  let key = 0;
  for (const m of text.matchAll(INLINE)) {
    const at = m.index ?? 0;
    if (at > last) out.push(text.slice(last, at));
    const tok = m[0];
    if (m[1]) {
      out.push(
        <code key={key++} className="rounded bg-muted px-1 font-mono text-[0.92em] [overflow-wrap:anywhere]">
          {tok.slice(1, -1)}
        </code>,
      );
    } else if (m[2]) {
      out.push(
        <strong key={key++} className="font-semibold">
          <Inline text={tok.slice(2, -2)} onGo={onGo} known={known} />
        </strong>,
      );
    } else if (m[4]) {
      out.push(
        <em key={key++}>
          <Inline text={tok.slice(1, -1)} onGo={onGo} known={known} />
        </em>,
      );
    } else if (m[5]) {
      const close = tok.indexOf("](");
      out.push(<Picture key={key++} label={tok.slice(2, close)} path={tok.slice(close + 2, -1)} known={known} thumb />);
    } else {
      const close = tok.indexOf("](");
      const label = tok.slice(1, close);
      const href = tok.slice(close + 2, -1);
      if (IMAGE_PATH.test(href) && !/^https?:\/\//.test(href)) {
        out.push(<Picture key={key++} label={label} path={href} known={known} thumb={false} />);
      } else if (href.startsWith("#")) {
        const id = href.slice(1);
        if (onGo && known?.has(id)) {
          out.push(
            <button
              key={key++}
              type="button"
              className="rounded font-medium text-chain underline underline-offset-2 hover:no-underline focus-visible:outline-2 focus-visible:outline-ring"
              onClick={() => onGo(id)}
            >
              {label}
            </button>,
          );
        } else {
          out.push(<span key={key++} className="font-medium">{label}</span>);
        }
      } else if (FILE_LINK.test(href) && onGo && known?.has(href)) {
        out.push(
          <button
            key={key++}
            type="button"
            title={href}
            className="rounded font-medium text-touch underline decoration-2 underline-offset-2 hover:no-underline focus-visible:outline-2 focus-visible:outline-ring"
            onClick={() => onGo(href)}
          >
            {label}
          </button>,
        );
      } else if (/^https?:\/\//.test(href)) {
        out.push(
          <a
            key={key++}
            href={href}
            target="_blank"
            rel="noreferrer noopener"
            className="text-chain underline underline-offset-2"
          >
            {label}
          </a>,
        );
      } else {
        // A repo path: it means nothing in a browser, so it is named, not linked.
        out.push(
          <span key={key++} className="font-medium" title={href}>
            {label}
          </span>,
        );
      }
    }
    last = at + tok.length;
  }
  if (last < text.length) out.push(text.slice(last));
  return <>{out}</>;
}

export function Markdown({
  lines,
  onGo,
  known,
}: {
  lines: readonly string[];
  onGo?: (id: string) => void;
  known?: Known;
}): ReactNode {
  const out: ReactNode[] = [];
  let fence: string[] | null = null;
  lines.forEach((raw, i) => {
    if (raw.trim().startsWith("```")) {
      if (fence === null) {
        fence = [];
      } else {
        out.push(
          <pre key={i} className="overflow-x-auto rounded-lg bg-muted p-2 font-mono text-xs leading-snug">
            {fence.join("\n")}
          </pre>,
        );
        fence = null;
      }
      return;
    }
    if (fence !== null) {
      fence.push(raw);
      return;
    }
    if (raw.trim() === "" || raw.trim() === "---") return;
    const indent = raw.length - raw.trimStart().length;
    const line = raw.trim();
    const pad = { paddingLeft: `${Math.min(indent, 8) * 0.6}rem` };
    const h = /^(#{2,4}) (.*)$/.exec(line);
    if (h) {
      out.push(
        <h4 key={i} className="mt-3 font-semibold">
          <Inline text={h[2]} onGo={onGo} known={known} />
        </h4>,
      );
      return;
    }
    const bullet = /^(- |\d+\. )(.*)$/.exec(line);
    if (bullet) {
      const marker = bullet[1].startsWith("-") ? "•" : bullet[1].trim();
      out.push(
        <p key={i} className="flex gap-2 leading-relaxed" style={pad}>
          <span aria-hidden="true" className="shrink-0 text-muted-foreground">
            {marker}
          </span>
          <span>
            <Inline text={bullet[2]} onGo={onGo} known={known} />
          </span>
        </p>,
      );
      return;
    }
    if (line.startsWith(">")) {
      out.push(
        <blockquote key={i} className="border-l-4 border-chain/60 pl-3 leading-relaxed" style={pad}>
          <Inline text={line.replace(/^>\s?/, "")} onGo={onGo} known={known} />
        </blockquote>,
      );
      return;
    }
    if (line.startsWith("|")) {
      if (/^\|[\s|:-]+\|$/.test(line)) return;
      const cells = line.replace(/^\||\|$/g, "").split("|").map((c) => c.trim());
      out.push(
        <p key={i} className="leading-relaxed" style={pad}>
          {cells.map((c, j) => (
            <span key={j}>
              {j > 0 && <span aria-hidden="true" className="px-1 text-muted-foreground">·</span>}
              <Inline text={c} onGo={onGo} known={known} />
            </span>
          ))}
        </p>,
      );
      return;
    }
    out.push(
      <p key={i} className="leading-relaxed" style={pad}>
        <Inline text={line} onGo={onGo} known={known} />
      </p>,
    );
  });
  return <div className="flex flex-col gap-1">{out}</div>;
}
