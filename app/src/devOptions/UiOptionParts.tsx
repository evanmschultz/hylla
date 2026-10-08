/**
 * THROWAWAY, DEV-ONLY: the pieces the screenshot options draw (`uiOptions.ts`).
 * Nothing here renders unless the build was made with VITE_HYLLA_UI_OPTIONS=1.
 */

import { Button } from "@/components/ui/button";
import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { goBack } from "@/lib/back";
import { LinkDot } from "@/lib/remote/LinkDot";
import { cn } from "@/lib/utils";
import { ArrowLeft01Icon, Cancel01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import * as React from "react";
import { createPortal } from "react-dom";
import {
  formatUiOptions,
  setPickerOpen,
  setSearchOpen,
  setUiOption,
  UI_OPTION_COUNT,
  type UiOptions,
  useCanGoBack,
  useLinkInfo,
  useLinkSlot,
  usePickerOpen,
  useScreenTitle,
  useSearchOpen,
  useUiOptions,
} from "./uiOptions";

/** The plain back arrow: where you came from, no words (DL-556 item 4). */
export function BackArrow({
  className,
  onBack,
}: {
  className?: string;
  /** What back does here; by default the app's one way back. */
  onBack?: () => void;
}): React.ReactElement {
  const can = useCanGoBack();
  return (
    <button
      type="button"
      aria-label="Back"
      disabled={onBack === undefined && !can}
      onClick={() => (onBack ? onBack() : goBack())}
      className={cn(
        // 44 by 44: the smallest target a finger hits reliably.
        "-ml-2 flex size-11 shrink-0 items-center justify-center rounded-md text-foreground outline-none focus-visible:ring-2 focus-visible:ring-primary disabled:invisible",
        className,
      )}
    >
      <HugeiconsIcon
        icon={ArrowLeft01Icon}
        size="1.375rem"
        strokeWidth={2}
        aria-hidden="true"
      />
    </button>
  );
}

/** The screen's name as one small line (A2; A3 too). */
export function SmallTitle(): React.ReactElement | null {
  const opt = useUiOptions();
  const title = useScreenTitle();
  if (opt === null) return null;
  if (opt.A === 1 || title === "") return null;
  return (
    <div
      data-small-title=""
      className="flex h-7 shrink-0 items-center justify-center px-4 text-sm font-semibold"
    >
      <span className="truncate">{title}</span>
    </div>
  );
}

/**
 * B2: the dot and its word, folded into the end of the screen's header row.
 * Drawn into that row's slot; a screen with no header row keeps the strip.
 */
export function FoldedLink(): React.ReactElement | null {
  const link = useLinkInfo();
  const slot = useLinkSlot();
  if (link === null || slot === null) return null;
  return createPortal(
    <span className="flex shrink-0 items-center [&_[role=dialog]]:right-0 [&_[role=dialog]]:left-auto">
      <LinkDot
        tone={link.tone}
        label={link.label}
        detail={link.detail}
        actions={link.actions}
        touch
      />
    </span>,
    slot,
  );
}

/** Whether B2 has a header row to fold into right now. */
export function useLinkFolded(): boolean {
  const opt = useUiOptions();
  const slot = useLinkSlot();
  return opt?.B === 2 && slot !== null;
}

const ITEM_NAME: Record<keyof UiOptions, string> = {
  A: "Screen title",
  B: "Connected indicator",
  C: "Board header search",
  D: "Terminal picker",
  E: "Desktop top bar",
};

/** The picker: one row per item, one button per option. */
function OptionsPicker(): React.ReactElement {
  const opt = useUiOptions();
  const open = useSearchOpen();
  if (opt === null) return <p className="p-4 text-sm">Options are off.</p>;
  return (
    <section
      aria-labelledby="uiopt-title"
      data-testid="uiopt-picker"
      className="flex flex-col gap-3 p-4"
    >
      <h2 id="uiopt-title" className="text-base font-semibold">
        UI options (dev) {formatUiOptions(opt)}
      </h2>
      {(Object.keys(ITEM_NAME) as (keyof UiOptions)[]).map((k) => (
        <div key={k} className="flex flex-col gap-1">
          <span className="text-sm text-muted-foreground">
            {k}: {ITEM_NAME[k]}
          </span>
          <div className="flex gap-2">
            {Array.from(
              { length: UI_OPTION_COUNT[k] + (k === "E" ? 1 : 0) },
              (_, i) => (k === "E" ? i : i + 1),
            ).map((v) => (
              <button
                key={v}
                type="button"
                data-uiopt={`${k}${v}`}
                aria-pressed={opt[k] === v}
                onClick={() => setUiOption(k, v as never)}
                className="size-11 rounded-md border text-base aria-pressed:border-primary aria-pressed:bg-primary aria-pressed:text-primary-foreground"
              >
                {v}
              </button>
            ))}
          </div>
        </div>
      ))}
      <div className="flex flex-wrap gap-2">
        <button
          type="button"
          data-uiopt="search"
          aria-pressed={open}
          onClick={() => setSearchOpen(!open)}
          className="h-11 rounded-md border px-3 text-sm aria-pressed:border-primary aria-pressed:bg-primary aria-pressed:text-primary-foreground"
        >
          Search open
        </button>
        <button
          type="button"
          onClick={() => setPickerOpen(false)}
          className="h-11 rounded-md border px-3 text-sm"
        >
          Close
        </button>
      </div>
    </section>
  );
}

/**
 * The picker in a sheet of its own, opened by a long press on the bar's
 * Sidebar item: kept out of the drawer's rail, so the drawer shows as it
 * would ship.
 */
export function OptionsSheet(): React.ReactElement | null {
  const opt = useUiOptions();
  const open = usePickerOpen();
  if (opt === null) return null;
  return (
    <Sheet open={open} onOpenChange={setPickerOpen}>
      <SheetContent
        side="bottom"
        showCloseButton={false}
        aria-describedby={undefined}
        className="max-h-[85dvh] gap-0 overflow-y-auto"
      >
        <SheetTitle className="sr-only">UI options</SheetTitle>
        <OptionsPicker />
      </SheetContent>
    </Sheet>
  );
}

/** The grab handle a bottom sheet shows: it says the sheet can be pulled away. */
function GrabHandle(): React.ReactElement {
  return (
    <div aria-hidden="true" className="flex justify-center pt-2 pb-1">
      <span className="h-1.5 w-10 rounded-full bg-muted-foreground/40" />
    </div>
  );
}

/** The picker's title row: what it asks, and a way out by name. */
function PickerHead({
  onCancel,
  titleAs,
}: {
  onCancel: () => void;
  titleAs: "sheet" | "plain";
}): React.ReactElement {
  const words = "Which terminal?";
  return (
    <div className="flex min-h-11 shrink-0 items-center gap-2 border-b border-border/60 pr-1 pl-4">
      {titleAs === "sheet" ? (
        <SheetTitle className="flex-1 text-base">{words}</SheetTitle>
      ) : (
        <h2 className="flex-1 text-base font-semibold">{words}</h2>
      )}
      {titleAs === "sheet" ? (
        <Button variant="ghost" size="touch" onClick={onCancel}>
          Cancel
        </Button>
      ) : (
        <Button
          variant="ghost"
          size="icon-touch"
          aria-label="Close"
          onClick={onCancel}
        >
          <HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
        </Button>
      )}
    </div>
  );
}

/**
 * Several terminals hold notices: which one? D1 a bottom sheet with a handle
 * and Cancel; D2 a small list rising from the Terminals item it came from.
 */
export function TerminalPicker({
  how,
  open,
  onOpenChange,
  anchor,
  children,
}: {
  how: 1 | 2;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** D2: the bar item the list rises from. */
  anchor: HTMLElement | null;
  children: React.ReactNode;
}): React.ReactElement | null {
  if (how === 1) {
    return (
      <Sheet open={open} onOpenChange={onOpenChange}>
        <SheetContent
          side="bottom"
          showCloseButton={false}
          aria-describedby={undefined}
          // Room under the last row on a phone with no home indicator too,
          // so it never sits on the glass's edge.
          className="max-h-[70dvh] gap-0 data-[side=bottom]:pb-[max(var(--safe-bottom,0px),1rem)]"
        >
          <GrabHandle />
          <PickerHead onCancel={() => onOpenChange(false)} titleAs="sheet" />
          <div className="min-h-0 overflow-y-auto">{children}</div>
        </SheetContent>
      </Sheet>
    );
  }
  if (!open) return null;
  return (
    <AnchoredList anchor={anchor} onClose={() => onOpenChange(false)}>
      {children}
    </AnchoredList>
  );
}

/** D2's list: above its bar item, its arrow on that item, kept on screen. */
function AnchoredList({
  anchor,
  onClose,
  children,
}: {
  anchor: HTMLElement | null;
  onClose: () => void;
  children: React.ReactNode;
}): React.ReactElement {
  const [at, setAt] = React.useState<{
    left: number;
    arrow: number;
    bottom: number;
  } | null>(null);
  const boxRef = React.useRef<HTMLDivElement | null>(null);
  React.useLayoutEffect(() => {
    const place = () => {
      const box = boxRef.current;
      if (anchor === null || box === null) return;
      const a = anchor.getBoundingClientRect();
      const width = box.offsetWidth;
      const gutter = 12;
      const centre = a.left + a.width / 2;
      const left = Math.min(
        Math.max(gutter, centre - width / 2),
        window.innerWidth - gutter - width,
      );
      setAt({
        left,
        arrow: centre - left,
        bottom: window.innerHeight - a.top + 10,
      });
    };
    place();
    window.addEventListener("resize", place);
    return () => window.removeEventListener("resize", place);
  }, [anchor]);
  React.useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [onClose]);
  return createPortal(
    <>
      <button
        type="button"
        aria-label="Close"
        tabIndex={-1}
        className="fixed inset-0 z-40 cursor-default bg-black/10"
        onClick={onClose}
      />
      <div
        ref={boxRef}
        role="dialog"
        aria-label="Which terminal?"
        style={
          at === null
            ? { visibility: "hidden", left: 0, bottom: 0 }
            : { left: at.left, bottom: at.bottom }
        }
        className="fixed z-50 flex max-h-[min(24rem,calc(100dvh-12rem))] w-[min(20rem,calc(100vw-1.5rem))] flex-col rounded-lg border bg-popover shadow-lg"
      >
        <PickerHead onCancel={onClose} titleAs="plain" />
        <div className="min-h-0 overflow-y-auto rounded-b-lg">{children}</div>
        {at !== null ? (
          <span
            aria-hidden="true"
            style={{ left: at.arrow }}
            className="absolute top-full -mt-[0.4rem] size-3 -translate-x-1/2 rotate-45 border-r border-b bg-popover"
          />
        ) : null}
      </div>
    </>,
    document.body,
  );
}
