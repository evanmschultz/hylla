import { Button } from "@/components/ui/button";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { cn } from "@/lib/utils";
import { labelFor } from "@/modules/tabs/lib/tabLabel";
import type { Tab } from "@/modules/tabs/lib/useTabs";
import { Add01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import type { ReactNode } from "react";

type Props = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** This phone's terminal tabs, in tab order. */
  terminals: readonly Tab[];
  activeId: number;
  onPick: (id: number) => void;
  onNew: () => void;
  /** The computer's own terminals, which a row mirrors here. */
  computer: ReactNode;
};

/**
 * Every terminal in one list, in words: the ones open here first, then the
 * ones running on the computer. A terminal is found by what it is, never by
 * which desktop session number a drawer footer happened to list it under.
 */
export function TerminalsSheet({
  open,
  onOpenChange,
  terminals,
  activeId,
  onPick,
  onNew,
  computer,
}: Props) {
  const pick = (fn: () => void) => () => {
    fn();
    onOpenChange(false);
  };
  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent
        side="bottom"
        showCloseButton={false}
        aria-describedby={undefined}
        data-testid="terminals-sheet"
        className="max-h-[80%] gap-0 rounded-t-xl pr-[var(--safe-right)] pb-[var(--safe-bottom)] pl-[var(--safe-left)]"
      >
        {/* Wraps rather than clips: at a big zoom the button drops under the
            title instead of running off the screen. */}
        <div className="flex min-h-12 shrink-0 flex-wrap items-center justify-between gap-x-2 border-b border-border/60 pr-1 pl-4">
          <SheetTitle className="text-base">Terminals</SheetTitle>
          <Button
            variant="ghost"
            className="h-11 gap-1.5 px-3"
            onClick={pick(onNew)}
          >
            <HugeiconsIcon icon={Add01Icon} size={16} strokeWidth={1.75} />
            New terminal
          </Button>
        </div>
        <div className="min-h-0 overflow-y-auto">
          <section aria-labelledby="terminals-here" className="py-1">
            <h2
              id="terminals-here"
              className="px-4 pt-2 pb-1 text-sm font-medium text-muted-foreground"
            >
              Open on this phone
            </h2>
            {terminals.length === 0 ? (
              <p className="px-4 py-2 text-sm text-muted-foreground">
                None yet.
              </p>
            ) : (
              <ul>
                {terminals.map((t) => (
                  <li key={t.id}>
                    <button
                      type="button"
                      onClick={pick(() => onPick(t.id))}
                      aria-current={t.id === activeId ? "page" : undefined}
                      className={cn(
                        "flex min-h-11 w-full items-center px-4 py-2 text-left text-base",
                        t.id === activeId
                          ? "font-medium text-foreground"
                          : "text-foreground/90",
                      )}
                    >
                      <span className="min-w-0 break-words">{labelFor(t)}</span>
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </section>
          {computer}
        </div>
      </SheetContent>
    </Sheet>
  );
}
