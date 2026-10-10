import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { ViewRowCrowded } from "@/lib/viewRow";
import {
  ArrowExpand01Icon,
  ArrowLeft01Icon,
  ArrowLeftRightIcon,
  ArrowRight01Icon,
  ArrowShrink01Icon,
  MinusSignIcon,
  MoreHorizontalIcon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { useContext, useEffect, useState } from "react";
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
  // In a narrow view whose row is crowded, as by the board's open search,
  // the two buttons would stand on a line of their own under the row,
  // beside nothing; there they go into the one menu instead, which stays on
  // the row beside the search.
  const crowded = useContext(ViewRowCrowded);
  const narrow = useNarrowView(more) && crowded;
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
      <DropdownMenu>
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
        <DropdownMenuContent align="end" className="w-auto min-w-44">
          {narrow ? (
            <>
              <DropdownMenuItem onSelect={onMinimize}>
                <HugeiconsIcon icon={MinusSignIcon} strokeWidth={1.75} />
                Minimize
              </DropdownMenuItem>
              {onDock ? (
                <DropdownMenuItem onSelect={onDock}>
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
