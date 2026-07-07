import type { ComponentProps, JSX } from "solid-js";
import { splitProps } from "solid-js";
import "./Button.css";

export type ButtonVariant = "primary" | "secondary";

export interface ButtonProps extends ComponentProps<"button"> {
  variant?: ButtonVariant;
  children: JSX.Element;
}

/** Hand-rolled button primitive: primary (accent-filled) or secondary (outline). */
export function Button(props: ButtonProps): JSX.Element {
  const [local, rest] = splitProps(props, ["variant", "class", "children"]);
  const variant = () => local.variant ?? "primary";
  return (
    <button
      class={`hy-button hy-button--${variant()} ${local.class ?? ""}`.trim()}
      {...rest}
    >
      {local.children}
    </button>
  );
}
