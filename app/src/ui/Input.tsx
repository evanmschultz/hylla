import type { ComponentProps, JSX } from "solid-js";
import { splitProps } from "solid-js";
import "./Input.css";

export type InputProps = ComponentProps<"input">;

/** Hand-rolled text input primitive. */
export function Input(props: InputProps): JSX.Element {
  const [local, rest] = splitProps(props, ["class"]);
  return <input class={`hy-input ${local.class ?? ""}`.trim()} {...rest} />;
}
