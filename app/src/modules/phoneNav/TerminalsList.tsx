import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import type { HyllaSidebarPanel } from "@/modules/sidebar/panels";
import { PhoneDrawerSection } from "@/modules/sidebar/PhoneDrawerSection";
import { tabMirroring } from "@/modules/tabs/lib/shellTabs";
import { labelFor } from "@/modules/tabs/lib/tabLabel";
import type { Tab } from "@/modules/tabs/lib/useTabs";
import type { RemoteTarget } from "@/modules/terminal/lib/remote-bridge";
import { Add01Icon, ComputerTerminal02Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { TERMINALS_VIEW } from "./usePhoneDrawer";

type Props = {
  /** This phone's terminal tabs, in tab order. */
  terminals: readonly Tab[];
  activeId: number;
  onPick: (id: number) => void;
  onNew: () => void;
  /** The paired computer, or null where none is paired. */
  desktop: { device: string; onAttach: (target: RemoteTarget) => void } | null;
};

/**
 * Every terminal in one list, in words: the ones open here first, then the
 * ones running on the computer. A terminal is found by what it is, never by
 * which desktop session number a drawer footer happened to list it under, and
 * each has one row: a computer terminal open here is listed here only.
 */
export function TerminalsList({
  terminals,
  activeId,
  onPick,
  onNew,
  desktop,
}: Props) {
  return (
    <section
      aria-labelledby="terminals-title"
      data-testid="terminals-list"
      className="flex h-full min-h-0 flex-col"
    >
      {/* Wraps rather than clips: at a big zoom the button drops under the
          title instead of running off the drawer. */}
      <div className="flex min-h-12 shrink-0 flex-wrap items-center justify-between gap-x-2 border-b border-border/60 pr-1 pl-4">
        <h2 id="terminals-title" className="text-base font-semibold">
          Terminals
        </h2>
        <Button
          variant="ghost"
          className="h-11 gap-1.5 px-3"
          aria-label="New terminal"
          onClick={onNew}
        >
          <HugeiconsIcon icon={Add01Icon} size={16} strokeWidth={1.75} />
          New
        </Button>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto">
        <section aria-labelledby="terminals-here" className="py-1">
          <h3
            id="terminals-here"
            className="px-4 pt-2 pb-1 text-sm font-medium text-muted-foreground"
          >
            Open on this phone
          </h3>
          {terminals.length === 0 ? (
            <p className="px-4 py-2 text-sm text-muted-foreground">None yet.</p>
          ) : (
            <ul>
              {terminals.map((t) => (
                <li key={t.id}>
                  <button
                    type="button"
                    onClick={() => onPick(t.id)}
                    aria-current={t.id === activeId ? "page" : undefined}
                    className={cn(
                      "flex min-h-11 w-full items-center px-4 py-2 text-left text-base outline-none focus-visible:ring-2 focus-visible:ring-primary focus-visible:ring-inset",
                      t.id === activeId
                        ? "bg-foreground/[0.07] font-medium text-foreground"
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
        <PhoneDrawerSection
          desktop={desktop}
          isOpenHere={(s) =>
            tabMirroring(terminals, {
              sessionId: s.id,
              shellPid: s.shell_pid,
            }) !== null
          }
        />
      </div>
    </section>
  );
}

/**
 * The list as one of the drawer's views, so it sits in the drawer's rail
 * beside the files and source control and opens where they open.
 */
export function terminalsPanel(props: Props): HyllaSidebarPanel {
  return {
    id: TERMINALS_VIEW,
    label: "Terminals",
    icon: ComputerTerminal02Icon,
    group: "primary",
    render: () => <TerminalsList {...props} />,
  };
}
