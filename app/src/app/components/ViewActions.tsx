import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import ArrowExpand01Icon from "@hugeicons/core-free-icons/ArrowExpand01Icon";
import ArrowLeft01Icon from "@hugeicons/core-free-icons/ArrowLeft01Icon";
import ArrowLeftRightIcon from "@hugeicons/core-free-icons/ArrowLeftRightIcon";
import ArrowRight01Icon from "@hugeicons/core-free-icons/ArrowRight01Icon";
import ArrowShrink01Icon from "@hugeicons/core-free-icons/ArrowShrink01Icon";
import MinusSignIcon from "@hugeicons/core-free-icons/MinusSignIcon";
import MoreHorizontalIcon from "@hugeicons/core-free-icons/MoreHorizontalIcon";
import { HugeiconsIcon } from "@hugeicons/react";
import { useEffect, useRef, useState } from "react";
import { FRAME_BUTTON_CLASS, FrameButton } from "./ViewFrame";

/** Below this a view's own row has no room for its buttons beside it. */
export const NARROW_VIEW_REM = 36;

/**
 * Whether the view holding `el` is narrower than {@link NARROW_VIEW_REM},
 * kept current as it is resized. In rem, so it follows the reader's text size.
 */
export function useNarrowView(el: HTMLElement | null): boolean {
  const [narrow, setNarrow] = useState(false);
  useEffect(() => {
    const view = el?.closest<HTMLElement>("[data-feature-surface]") ?? null;
    if (view === null || typeof ResizeObserver === "undefined") return;
    const read = () => {
      const rem =
        Number.parseFloat(
          getComputedStyle(document.documentElement).fontSize,
        ) || 16;
      // A view not laid out yet has no width to judge by.
      const width = view.clientWidth;
      setNarrow(width > 0 && width < NARROW_VIEW_REM * rem);
    };
    read();
    const watch = new ResizeObserver(read);
    watch.observe(view);
    return () => watch.disconnect();
  }, [el]);
  return narrow;
}

/** A view's controls in its sidebar: one way out, to the main area. */
export function SidebarViewActions({
  name,
  onExpand,
}: {
  name: string;
  onExpand: () => void;
}) {
  return (
    <FrameButton
      icon={ArrowExpand01Icon}
      text="Expand"
      name={`Expand ${name.toLowerCase()}`}
      onClick={onExpand}
    />
  );
}

/** Another open view this one can trade places with. */
export type SwapTarget = { id: string; name: string };

/**
 * A view's controls in the main area. The two common moves are buttons; the
 * rest sit in one menu so the bar stays short.
 */
export function MainViewActions({
  name,
  canMoveLeft,
  canMoveRight,
  swapWith,
  onMinimize,
  onMove,
  onSwap,
  onDock,
}: {
  name: string;
  canMoveLeft: boolean;
  canMoveRight: boolean;
  swapWith: readonly SwapTarget[];
  onMinimize: () => void;
  onMove: (by: -1 | 1) => void;
  onSwap: (id: string) => void;
  /** Absent for a view that cannot live in a sidebar. */
  onDock?: () => void;
}) {
  const lower = name.toLowerCase();
  const [more, setMore] = useState<HTMLButtonElement | null>(null);
  // In a narrow view the two buttons wrap onto lines of their own under the
  // row, beside nothing; there they go into the one menu instead, which
  // stays on the row.
  const narrow = useNarrowView(more);
  // Minimize and To sidebar take the view, and this menu's button, away; the
  // app puts focus where the view went. A modal menu pulls that focus back
  // into itself while it closes, then hands it to the button that is gone,
  // which leaves it nowhere: so the menu traps nothing, and after one of
  // these it gives no focus back.
  const left = useRef(false);
  const leave = (action: () => void) => () => {
    left.current = true;
    action();
  };
  return (
    <>
      {narrow ? null : (
        <FrameButton
          icon={MinusSignIcon}
          text="Minimize"
          name={`Minimize ${lower}`}
          onClick={onMinimize}
        />
      )}
      <DropdownMenu modal={false}>
        <DropdownMenuTrigger asChild>
          <button
            ref={setMore}
            type="button"
            aria-label={`More for ${lower}`}
            title={`More for ${lower}`}
            className={FRAME_BUTTON_CLASS}
          >
            <HugeiconsIcon
              icon={MoreHorizontalIcon}
              size={13}
              strokeWidth={1.75}
            />
          </button>
        </DropdownMenuTrigger>
        <DropdownMenuContent
          align="end"
          className="w-auto min-w-44"
          onCloseAutoFocus={(e) => {
            if (!left.current) return;
            left.current = false;
            e.preventDefault();
          }}
        >
          {narrow ? (
            <>
              <DropdownMenuItem onSelect={leave(onMinimize)}>
                <HugeiconsIcon icon={MinusSignIcon} strokeWidth={1.75} />
                Minimize
              </DropdownMenuItem>
              {onDock ? (
                <DropdownMenuItem onSelect={leave(onDock)}>
                  <HugeiconsIcon icon={ArrowShrink01Icon} strokeWidth={1.75} />
                  To sidebar
                </DropdownMenuItem>
              ) : null}
              <DropdownMenuSeparator />
            </>
          ) : null}
          <DropdownMenuItem disabled={!canMoveLeft} onSelect={() => onMove(-1)}>
            <HugeiconsIcon icon={ArrowLeft01Icon} strokeWidth={1.75} />
            Move left
          </DropdownMenuItem>
          <DropdownMenuItem disabled={!canMoveRight} onSelect={() => onMove(1)}>
            <HugeiconsIcon icon={ArrowRight01Icon} strokeWidth={1.75} />
            Move right
          </DropdownMenuItem>
          {swapWith.length > 0 ? <DropdownMenuSeparator /> : null}
          {swapWith.map((t) => (
            <DropdownMenuItem key={t.id} onSelect={() => onSwap(t.id)}>
              <HugeiconsIcon icon={ArrowLeftRightIcon} strokeWidth={1.75} />
              Swap with {t.name}
            </DropdownMenuItem>
          ))}
        </DropdownMenuContent>
      </DropdownMenu>
      {onDock && !narrow ? (
        <FrameButton
          icon={ArrowShrink01Icon}
          text="To sidebar"
          name={`Move ${lower} to sidebar`}
          onClick={onDock}
        />
      ) : null}
    </>
  );
}
