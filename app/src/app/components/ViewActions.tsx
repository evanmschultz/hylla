import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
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
import { FRAME_BUTTON_CLASS, FrameButton } from "./ViewFrame";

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
  return (
    <>
      <FrameButton
        icon={MinusSignIcon}
        text="Minimize"
        name={`Minimize ${lower}`}
        onClick={onMinimize}
      />
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <button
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
      {onDock ? (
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
