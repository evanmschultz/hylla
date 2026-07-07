import type { ComponentProps, JSX } from "solid-js";
import { splitProps } from "solid-js";
import "./Panel.css";

export type PanelProps = ComponentProps<"section">;

/** Hand-rolled surface container: raised card with a border + radius. */
export function Panel(props: PanelProps): JSX.Element {
  const [local, rest] = splitProps(props, ["class", "children"]);
  return (
    <section class={`hy-panel ${local.class ?? ""}`.trim()} {...rest}>
      {local.children}
    </section>
  );
}
