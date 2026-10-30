import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { useShortcutLabel } from "@/modules/shortcuts";
import { type NewTabHandlers, NewTabMenuItems } from "@/modules/tabs";
import CommandIcon from "@hugeicons/core-free-icons/CommandIcon";
import Layers01Icon from "@hugeicons/core-free-icons/Layers01Icon";
import MoreHorizontalIcon from "@hugeicons/core-free-icons/MoreHorizontalIcon";
import PlusSignIcon from "@hugeicons/core-free-icons/PlusSignIcon";
import Search01Icon from "@hugeicons/core-free-icons/Search01Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import { type RefObject, useRef } from "react";

type Props = NewTabHandlers & {
  /** What the header has no room to show, and so offers here. */
  palette: boolean;
  search: boolean;
  spaces: boolean;
  newTab: boolean;
  onOpenCommandPalette: () => void;
  onSearch: () => void;
  onOpenSpaces: () => void;
  triggerRef: RefObject<HTMLButtonElement | null>;
};

/**
 * The header's overflow: every control a narrow header (a small window, a big
 * zoom) cannot fit stays one menu away, never clipped out of reach.
 */
export function HeaderMore({
  palette,
  search,
  spaces,
  newTab: showNewTab,
  onOpenCommandPalette,
  onSearch,
  onOpenSpaces,
  triggerRef,
  ...newTab
}: Props) {
  // An action that takes focus (the palette, the search field, the spaces
  // list) runs once the menu has closed, or the menu hands focus back to its
  // button after it. For the palette that hand-back bounces off the dialog's
  // focus trap, which selects what was typed so the next key replaces it.
  const pending = useRef<(() => void) | null>(null);
  const paletteKey = useShortcutLabel("commandPalette.open");
  const searchKey = useShortcutLabel("search.focus");
  const spacesKey = useShortcutLabel("space.overview");

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          ref={triggerRef}
          variant="ghost"
          size="icon-sm"
          title="More"
          aria-label="More"
          data-testid="header-more"
          className="size-7 shrink-0 rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
        >
          <HugeiconsIcon
            icon={MoreHorizontalIcon}
            size={16}
            strokeWidth={1.75}
          />
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent
        align="end"
        // Never wider than the room the menu keeps clear of the window's
        // edges: the smallest window at 200% is narrower than its usual width.
        className="min-w-[min(calc(var(--spacing)*52),var(--radix-dropdown-menu-content-available-width))]"
        onCloseAutoFocus={(e) => {
          const run = pending.current;
          pending.current = null;
          if (!run) return;
          e.preventDefault();
          run();
        }}
      >
        {palette && (
          <DropdownMenuItem
            onSelect={() => {
              pending.current = onOpenCommandPalette;
            }}
          >
            <HugeiconsIcon icon={CommandIcon} size={14} strokeWidth={1.75} />
            <span className="flex-1">Command palette</span>
            <Key label={paletteKey} />
          </DropdownMenuItem>
        )}
        {search && (
          <DropdownMenuItem
            onSelect={() => {
              pending.current = onSearch;
            }}
          >
            <HugeiconsIcon icon={Search01Icon} size={14} strokeWidth={1.75} />
            <span className="flex-1">Search</span>
            <Key label={searchKey} />
          </DropdownMenuItem>
        )}
        {spaces && (
          <DropdownMenuItem
            onSelect={() => {
              pending.current = onOpenSpaces;
            }}
          >
            <HugeiconsIcon icon={Layers01Icon} size={14} strokeWidth={1.75} />
            <span className="flex-1">Spaces and tabs</span>
            <Key label={spacesKey} />
          </DropdownMenuItem>
        )}
        {showNewTab && (
          <DropdownMenuSub>
            <DropdownMenuSubTrigger>
              <HugeiconsIcon icon={PlusSignIcon} size={14} strokeWidth={1.75} />
              <span className="flex-1">New tab</span>
            </DropdownMenuSubTrigger>
            <DropdownMenuSubContent className="min-w-44">
              <NewTabMenuItems {...newTab} />
            </DropdownMenuSubContent>
          </DropdownMenuSub>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function Key({ label }: { label: string }) {
  if (!label) return null;
  return <span className="text-small text-muted-foreground">{label}</span>;
}
