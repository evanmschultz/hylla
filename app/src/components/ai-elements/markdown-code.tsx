"use client";

import { isValidElement, type ReactNode } from "react";
import { ChatCodeBlock } from "./chat-code";

export function markdownCodeText(children?: ReactNode): string {
  if (children == null || typeof children === "boolean") return "";
  if (typeof children === "string" || typeof children === "number") {
    return String(children);
  }
  if (Array.isArray(children)) {
    return children.map((child) => markdownCodeText(child)).join("");
  }
  if (isValidElement<{ children?: ReactNode }>(children)) {
    return markdownCodeText(children.props.children);
  }
  return "";
}

/**
 * Streamdown `components.code` override. Handles both inline (`code`) and
 * fenced blocks. Fenced blocks delegate to the Lezer-based renderer; inline
 * stays a plain pill.
 *
 * A fence is known by Streamdown's `data-block` mark, not by its language:
 * a fence written with no language has none, and drawn as the pill its lines
 * ran together into one.
 */
export function MarkdownCode({
  className,
  children,
  // The parse tree Streamdown hands every component; on an element it would
  // be written out as the attribute `node="[object Object]"`.
  node: _node,
  ...rest
}: {
  className?: string;
  children?: ReactNode;
  node?: unknown;
  "data-block"?: unknown;
}) {
  const match = className?.match(/language-(\w+)/);
  if (!match && !("data-block" in rest)) {
    return (
      <code
        className="rounded-sm bg-muted/70 px-1.5 py-0.5 font-mono text-[0.6875rem] text-foreground"
        {...rest}
      >
        {children}
      </code>
    );
  }

  const code = markdownCodeText(children).replace(/\n$/, "");
  return <ChatCodeBlock code={code} lang={match?.[1] ?? null} />;
}
