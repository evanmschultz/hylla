import type { CSSProperties, ReactElement, Ref } from "react";
import "./flow.css";

/**
 * The hover box: a thing's whole name and one line about it, standing still
 * beside it. It takes no press, so the pointer reaches what lies under it
 * (flow.css). Not linked to its thing by aria-describedby: the thing's own
 * name already holds the name, and words that come a moment after the focus
 * are not read with it.
 */
export function HoverBox({
  ref,
  name,
  detail,
  style,
}: {
  readonly ref?: Ref<HTMLDivElement>;
  /** The whole name, never cut. */
  readonly name: string;
  /** One line about it, when there is one. */
  readonly detail?: string;
  /** Where it stands in its positioned parent. */
  readonly style: CSSProperties;
}): ReactElement {
  return (
    <div ref={ref} className="flow-hover" role="tooltip" style={style}>
      <p className="flow-hover-title">{name}</p>
      {detail !== undefined && <p className="flow-hover-detail">{detail}</p>}
    </div>
  );
}
