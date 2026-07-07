import type { JSX } from "solid-js";
import "./Alert.css";

export interface AlertProps {
  children: JSX.Element;
}

/**
 * Error-branch primitive every data loader in this app renders on failure.
 *
 * `role="alert"` + `data-tone="error"` together are what Playwright/QA
 * assert against — SolidJS `createResource` swallows thrown errors, so a
 * bare `console.error` is not sufficient evidence a failure surfaced to
 * the user; this element is.
 */
export function Alert(props: AlertProps): JSX.Element {
  return (
    <div class="hy-alert" role="alert" data-tone="error">
      {props.children}
    </div>
  );
}
