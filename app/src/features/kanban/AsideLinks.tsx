import type { LinkRequest } from "@/lib/hylla";
import { LINK_LOOK } from "@/modules/markdown/MarkdownText";
import { Fragment, type ReactElement, useContext } from "react";
import { linkTargetName } from "./board";
import { LinkOpenerContext } from "./CardText";
import { LinkRowContext } from "./LinkRow";

/** What a link points at, in plain words, as "Copy my text" copies it. */
export function linkTarget({ target: t }: LinkRequest): string {
  if (t.kind === "file") return t.path;
  if (t.kind === "person") return t.name;
  return t.id;
}

/**
 * The "Links:" line under a set-aside draft. A linked card the board holds
 * is its title, pressed to open it as a link in a card's text opens; any
 * other link is its plain words, a card the page does not know by its id.
 */
export function AsideLinks({
  links,
}: {
  links: readonly LinkRequest[];
}): ReactElement {
  return (
    <p className="text-body break-words">
      Links:{" "}
      {links.map((link, i) => (
        <Fragment key={link.key}>
          {i > 0 && ", "}
          <AsideLink link={link} />
        </Fragment>
      ))}
    </p>
  );
}

function AsideLink({ link }: { link: LinkRequest }): ReactElement | string {
  const opener = useContext(LinkOpenerContext);
  const host = useContext(LinkRowContext);
  const { target } = link;
  if (target.kind !== "card" || host === null) return linkTarget(link);
  const title = linkTargetName(target, host.card, host.board);
  const open =
    title === null ? null : (opener?.({ key: link.key, target }) ?? null);
  if (title === null || open === null) return linkTarget(link);
  return (
    <a
      href={`#${link.key}`}
      className={LINK_LOOK}
      onClick={(e) => {
        e.preventDefault();
        open(e.currentTarget);
      }}
    >
      {title}
    </a>
  );
}
