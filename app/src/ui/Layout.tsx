import type { JSX } from "solid-js";
import { For } from "solid-js";
import "./Layout.css";

export interface NavItem {
  id: string;
  label: string;
}

export interface LayoutProps {
  items: NavItem[];
  active: string;
  onSelect: (id: string) => void;
  children: JSX.Element;
}

/** App shell: a left nav rail plus a main content region. */
export function Layout(props: LayoutProps): JSX.Element {
  return (
    <div class="hy-layout">
      <nav class="hy-layout__nav" aria-label="Primary">
        <span class="hy-layout__brand">Hylla</span>
        <ul class="hy-layout__nav-list">
          <For each={props.items}>
            {(item) => (
              <li>
                <button
                  type="button"
                  class="hy-layout__nav-item"
                  aria-current={props.active === item.id ? "page" : undefined}
                  data-active={props.active === item.id}
                  onClick={() => props.onSelect(item.id)}
                >
                  {item.label}
                </button>
              </li>
            )}
          </For>
        </ul>
      </nav>
      <main class="hy-layout__main">{props.children}</main>
    </div>
  );
}
