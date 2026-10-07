/**
 * THROWAWAY, DEV-ONLY: the pieces the screenshot options draw (`uiOptions.ts`).
 * Nothing here renders unless the build was made with VITE_HYLLA_UI_OPTIONS=1.
 */

import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { goBack } from "@/lib/back";
import { LinkDot } from "@/lib/remote/LinkDot";
import { cn } from "@/lib/utils";
import type { HyllaSidebarPanel } from "@/modules/sidebar/panels";
import { ArrowLeft01Icon, Settings01Icon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import type * as React from "react";
import {
  formatUiOptions,
  resetSampleNotices,
  setSearchOpen,
  setUiOption,
  UI_OPTION_COUNT,
  type UiOptions,
  useCanGoBack,
  useLinkInfo,
  useScreenTitle,
  useSearchOpen,
  useUiOptions,
} from "./uiOptions";

/** A count on an icon: a circle, round by nature (DL-551 item 1). */
export function CountBubble({
  count,
  className,
}: {
  count: number;
  className?: string;
}): React.ReactElement | null {
  if (count <= 0) return null;
  return (
    <span
      data-count-bubble=""
      className={cn(
        "inline-flex h-[1.125rem] min-w-[1.125rem] items-center justify-center rounded-full bg-destructive px-1 text-[0.6875rem] leading-none font-semibold text-white tabular-nums",
        className,
      )}
    >
      {count}
    </span>
  );
}

/** The plain back arrow: where you came from, no words (DL-556 item 4). */
export function BackArrow({
  className,
}: {
  className?: string;
}): React.ReactElement {
  const can = useCanGoBack();
  return (
    <button
      type="button"
      aria-label="Back"
      disabled={!can}
      onClick={() => goBack()}
      className={cn(
        "flex h-9 w-11 shrink-0 items-center justify-center rounded-md text-foreground outline-none focus-visible:ring-2 focus-visible:ring-primary disabled:invisible",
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

/**
 * The thin strip under the phone's status bar (B1, B2): the back arrow at the
 * left, the link dot beside it, and under A3 the screen's name in the middle.
 */
export function PhoneStrip(): React.ReactElement | null {
  const opt = useUiOptions();
  const link = useLinkInfo();
  const title = useScreenTitle();
  if (opt === null || opt.B === 3) return null;
  return (
    <div
      data-phone-strip=""
      className="relative flex h-9 shrink-0 items-center gap-0.5 px-1"
    >
      <BackArrow />
      {link ? (
        <LinkDot
          tone={link.tone}
          label={link.label}
          detail={link.detail}
          actions={link.actions}
          touch
          strip={opt.B === 1}
          dotOnly={opt.B === 2}
        />
      ) : null}
      {opt.A === 3 && title !== "" ? (
        <span className="pointer-events-none absolute inset-x-24 truncate text-center text-sm font-semibold">
          {title}
        </span>
      ) : null}
    </div>
  );
}

/** The screen's name as one small line (A2; A3 too where B3 leaves no strip). */
export function SmallTitle(): React.ReactElement | null {
  const opt = useUiOptions();
  const title = useScreenTitle();
  if (opt === null) return null;
  const show = opt.A === 2 || (opt.A === 3 && opt.B === 3);
  if (!show || title === "") return null;
  return (
    <div
      data-small-title=""
      className="flex h-7 shrink-0 items-center justify-center px-4 text-sm font-semibold"
    >
      <span className="truncate">{title}</span>
    </div>
  );
}

/** The link dot as the bottom bar's last item (B3). */
export function BarLinkDot(): React.ReactElement | null {
  const link = useLinkInfo();
  if (link === null) return null;
  return (
    <div className="flex min-h-[3.0625rem] w-11 shrink-0 items-center justify-center [&_[role=dialog]]:right-0 [&_[role=dialog]]:left-auto">
      <LinkDot
        tone={link.tone}
        label={link.label}
        detail={link.detail}
        actions={link.actions}
        touch
        dotOnly
      />
    </div>
  );
}

const ITEM_NAME: Record<keyof UiOptions, string> = {
  A: "Screen title",
  B: "Connected strip",
  C: "Board search",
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
          data-uiopt="notices"
          onClick={resetSampleNotices}
          className="h-11 rounded-md border px-3 text-sm"
        >
          Reset sample notices
        </button>
      </div>
    </section>
  );
}

/** The picker as a drawer view, listed first, only in an options build. */
export function uiOptionsPanel(): HyllaSidebarPanel {
  return {
    id: "uiopt",
    label: "UI options",
    icon: Settings01Icon,
    group: "primary",
    render: () => <OptionsPicker />,
  };
}

/** Several terminals hold notices: which one? D1 a sheet, D2 a list above the bar. */
export function TerminalPicker({
  how,
  open,
  onOpenChange,
  children,
}: {
  how: 1 | 2;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  children: React.ReactNode;
}): React.ReactElement | null {
  if (how === 1) {
    return (
      <Sheet open={open} onOpenChange={onOpenChange}>
        <SheetContent
          side="bottom"
          showCloseButton={false}
          aria-describedby={undefined}
          className="max-h-[70dvh] gap-0"
        >
          <SheetTitle className="flex h-12 shrink-0 items-center border-b border-border/60 px-4 text-base">
            Which terminal?
          </SheetTitle>
          <div className="min-h-0 overflow-y-auto pb-[var(--safe-bottom)]">
            {children}
          </div>
        </SheetContent>
      </Sheet>
    );
  }
  if (!open) return null;
  return (
    <>
      <button
        type="button"
        aria-label="Close"
        className="fixed inset-0 z-40 cursor-default"
        onClick={() => onOpenChange(false)}
      />
      <div
        role="dialog"
        aria-label="Which terminal?"
        className="absolute bottom-full left-1/2 z-50 mb-2 w-[min(20rem,calc(100vw-2rem))] -translate-x-1/2 overflow-hidden rounded-lg border bg-popover shadow-lg"
      >
        {children}
      </div>
    </>
  );
}
