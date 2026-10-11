import { Button } from "@/components/ui/button";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { useAttentionByTab } from "@/modules/agents/store/attention";
import { desktopSession } from "@/modules/sidebar/lib/desktopSession";
import { PhoneDrawerSection } from "@/modules/sidebar/PhoneDrawerSection";
import { type TerminalsListProps, useTerminalRows } from "./TerminalsList";

/** How many terminals hold something new: two or more ask which one. */
export function terminalsWithNews(counts: ReadonlyMap<number, number>): number {
  let n = 0;
  for (const c of counts.values()) if (c > 0) n += 1;
  return n;
}

/**
 * Several terminals hold something new and Terminals was tapped: which one?
 * A sheet from the bottom, on every size (DL-578 item 3), listing only the
 * terminals with news, each with its count. A pick opens that terminal; Cancel,
 * a tap outside or Escape leaves the screen as it was.
 */
export function TerminalPicker({
  open,
  onOpenChange,
  ...list
}: TerminalsListProps & {
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  return (
    <Sheet open={open} onOpenChange={onOpenChange}>
      <SheetContent
        side="bottom"
        showCloseButton={false}
        aria-describedby={undefined}
        data-testid="terminal-picker"
        // Room under the last row on a phone with no home indicator too, so
        // it never sits on the glass's edge.
        className="max-h-[70dvh] gap-0 data-[side=bottom]:pb-[max(var(--safe-bottom,0px),1rem)]"
      >
        {open ? (
          <PickerBody {...list} onDone={() => onOpenChange(false)} />
        ) : null}
      </SheetContent>
    </Sheet>
  );
}

/** Mounted only while open, so the computer's listing is read only then. */
function PickerBody({
  onDone,
  ...props
}: TerminalsListProps & { onDone: () => void }) {
  const { computer, rows } = useTerminalRows(props);
  const counts = useAttentionByTab();
  const withNews = rows.filter(
    (r) => r.tabId !== null && (counts.get(r.tabId) ?? 0) > 0,
  );
  const { desktop } = props;
  return (
    <>
      <div className="flex min-h-12 shrink-0 items-center gap-2 border-b border-border/60 pr-1 pl-4">
        <SheetTitle className="flex-1 text-section">Which terminal?</SheetTitle>
        <Button variant="ghost" size="touch" onClick={onDone}>
          Cancel
        </Button>
      </div>
      <div className="min-h-0 overflow-y-auto">
        <PhoneDrawerSection
          rows={withNews}
          activeId={props.activeId}
          computer={computer}
          counts={counts}
          onPick={(id) => {
            onDone();
            props.onPick(id);
          }}
          onOpen={(s) => {
            onDone();
            desktop?.onAttach({
              ...desktopSession(desktop.device),
              sessionId: s.id,
              shellPid: s.shell_pid,
            });
          }}
        />
      </div>
    </>
  );
}
