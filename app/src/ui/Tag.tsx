import type { ComponentProps, JSX } from "solid-js";
import { splitProps } from "solid-js";
import "./Tag.css";

export type TagTone = "neutral" | "accent" | "danger";

export interface TagProps extends ComponentProps<"span"> {
  tone?: TagTone;
  children: JSX.Element;
}

/** Hand-rolled small label chip, e.g. for a node kind or language badge. */
export function Tag(props: TagProps): JSX.Element {
  const [local, rest] = splitProps(props, ["tone", "class", "children"]);
  const tone = () => local.tone ?? "neutral";
  return (
    <span
      class={`hy-tag hy-tag--${tone()} ${local.class ?? ""}`.trim()}
      data-tone={tone()}
      {...rest}
    >
      {local.children}
    </span>
  );
}
