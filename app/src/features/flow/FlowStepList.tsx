/**
 * The list an arrow key opens when its step reaches several boxes: a listbox
 * of their names, in the order the step found them. It takes the keys as it
 * opens. Up and Down move through it, Home and End go to its ends, Enter or
 * a press on a name picks it, and Escape closes it; the surface gives the
 * keys back to the box it opened from. Left and Right do nothing while it is
 * open; with Cmd, Ctrl or Alt they are the app's. A press anywhere in it keeps the keys in the list; when the keys
 * leave it, it closes. The wheel scrolls it while it can scroll that way. Nothing happens on hover, and
 * every colour is the theme's (flow.css).
 */
import {
  type CSSProperties,
  type ReactElement,
  type Ref,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";

export interface FlowStepListProps {
  /** The list's accessible name, shown above the names. */
  readonly label: string;
  readonly names: readonly string[];
  /** Where the list sits in the view. */
  readonly style?: CSSProperties;
  readonly rootRef?: Ref<HTMLDivElement>;
  /** A name picked, by its place in names. */
  readonly onPick: (place: number) => void;
  /** Closed with no pick: by Escape when back, else by the keys leaving it. */
  readonly onClose: (back: boolean) => void;
}

export function FlowStepList({
  label,
  names,
  style,
  rootRef,
  onPick,
  onClose,
}: FlowStepListProps): ReactElement {
  const listRef = useRef<HTMLDivElement>(null);
  const [active, setActive] = useState(0);
  const baseId = useId();
  const labelId = `${baseId}-label`;
  const optionId = (place: number) => `${baseId}-${place}`;
  useLayoutEffect(() => {
    listRef.current?.focus({ preventScroll: true });
  }, []);
  // The name that has the keys comes into view in a list longer than its
  // room when it gets the keys, and only then: the wheel scrolls it freely.
  const activeId = optionId(active);
  useLayoutEffect(() => {
    document.getElementById(activeId)?.scrollIntoView?.({
      block: "nearest",
    });
  }, [activeId]);
  const last = names.length - 1;
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: a press here only keeps the keys in the listbox, which takes them.
    <div
      ref={rootRef}
      className="flow-step"
      style={style}
      onMouseDown={(e) => {
        e.preventDefault();
      }}
      onBlur={(e) => {
        const next = e.relatedTarget;
        if (next instanceof Node && e.currentTarget.contains(next)) return;
        onClose(false);
      }}
    >
      <p id={labelId} className="flow-step-label">
        {label}
      </p>
      <div
        ref={listRef}
        role="listbox"
        tabIndex={0}
        className="flow-step-list"
        aria-labelledby={labelId}
        aria-activedescendant={optionId(active)}
        onKeyDown={(e) => {
          switch (e.key) {
            case "ArrowDown":
              setActive((place) => Math.min(last, place + 1));
              break;
            case "ArrowUp":
              setActive((place) => Math.max(0, place - 1));
              break;
            case "Home":
              setActive(0);
              break;
            case "End":
              setActive(last);
              break;
            case "Enter":
            case " ":
              onPick(active);
              break;
            case "ArrowLeft":
            case "ArrowRight":
              // A chord belongs to the app or the system.
              if (e.ctrlKey || e.altKey || e.metaKey) return;
              break;
            case "Escape":
              onClose(true);
              break;
            default:
              return;
          }
          e.preventDefault();
          e.stopPropagation();
        }}
      >
        {names.map((name, place) => (
          // biome-ignore lint/a11y/useKeyWithClickEvents: the list itself takes the keys, by aria-activedescendant.
          <div
            // biome-ignore lint/suspicious/noArrayIndexKey: two boxes may share a name; the place is the option.
            key={place}
            id={optionId(place)}
            role="option"
            tabIndex={-1}
            aria-selected={place === active}
            className="flow-step-option"
            onClick={() => onPick(place)}
          >
            {name}
          </div>
        ))}
      </div>
    </div>
  );
}
