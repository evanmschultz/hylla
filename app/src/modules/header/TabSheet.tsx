import { Button } from "@/components/ui/button";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { cn } from "@/lib/utils";
import type { Tab } from "@/modules/tabs";
import { labelFor, TabIcon } from "@/modules/tabs";
import { Add01Icon, Cancel01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { useState } from "react";

type Props = {
  tabs: Tab[];
  activeId: number;
  onSelect: (id: number) => void;
  onClose: (id: number) => void;
  onNew: () => void;
};

/**
 * Phone tab switcher: a finger-sized list in a bottom sheet, because a
 * scrolled-away tab in the header strip is out of reach on a narrow screen.
 */
export function TabSheet({ tabs, activeId, onSelect, onClose, onNew }: Props) {
  const [open, setOpen] = useState(false);
  const pick = (fn: () => void) => () => {
    fn();
    setOpen(false);
  };

  return (
    <>
      <Button
        variant="ghost"
        size="icon"
        className="size-11 shrink-0 rounded-md text-muted-foreground hover:bg-accent hover:text-foreground"
        onClick={() => setOpen(true)}
        title="Tabs"
        aria-label={`Tabs (${tabs.length})`}
      >
        <span className="flex h-5 min-w-5 items-center justify-center rounded-[5px] border-[1.5px] border-current px-1 text-[11px] font-semibold tabular-nums">
          {tabs.length}
        </span>
      </Button>
      <Sheet open={open} onOpenChange={setOpen}>
        <SheetContent
          side="bottom"
          showCloseButton={false}
          aria-describedby={undefined}
          className="max-h-[70%] gap-0 rounded-t-xl pr-[env(safe-area-inset-right)] pb-[env(safe-area-inset-bottom)] pl-[env(safe-area-inset-left)]"
        >
          <div className="flex h-12 shrink-0 items-center justify-between border-b border-border/60 pr-1 pl-4">
            <SheetTitle className="text-sm">Tabs</SheetTitle>
            <Button
              variant="ghost"
              className="h-11 gap-1.5 px-3"
              onClick={pick(onNew)}
            >
              <HugeiconsIcon icon={Add01Icon} size={16} strokeWidth={1.75} />
              New
            </Button>
          </div>
          <ul className="min-h-0 overflow-y-auto py-1">
            {tabs.map((t) => (
              <li key={t.id} className="flex items-center pr-1">
                <button
                  type="button"
                  onClick={pick(() => onSelect(t.id))}
                  aria-current={t.id === activeId ? "page" : undefined}
                  className={cn(
                    "flex h-11 min-w-0 flex-1 items-center gap-2.5 px-4 text-left text-sm",
                    t.id === activeId
                      ? "font-medium text-foreground"
                      : "text-muted-foreground",
                  )}
                >
                  <TabIcon tab={t} />
                  <span className="truncate">{labelFor(t)}</span>
                </button>
                <Button
                  variant="ghost"
                  size="icon"
                  className="size-11 shrink-0 text-muted-foreground"
                  onClick={() => onClose(t.id)}
                  aria-label={`Close ${labelFor(t)}`}
                >
                  <HugeiconsIcon
                    icon={Cancel01Icon}
                    size={14}
                    strokeWidth={2}
                  />
                </Button>
              </li>
            ))}
          </ul>
        </SheetContent>
      </Sheet>
    </>
  );
}
