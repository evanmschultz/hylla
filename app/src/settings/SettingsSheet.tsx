import { Button } from "@/components/ui/button";
import {
  Sheet,
  SheetClose,
  SheetContent,
  SheetTitle,
} from "@/components/ui/sheet";
import {
  isPhoneBuild,
  useSettingsSheet,
} from "@/modules/settings/settingsSheet";
import Cancel01Icon from "@hugeicons/core-free-icons/Cancel01Icon";
import { HugeiconsIcon } from "@hugeicons/react";
import { type JSX, lazy, Suspense } from "react";

// Lazy: the settings sections stay out of the main bundle until the sheet opens.
const LazySettingsApp = lazy(() =>
  import("./SettingsApp").then(({ SettingsApp }) => ({ default: SettingsApp })),
);

/** Compact/phone settings host; desktop widths use the separate settings window. */
export function SettingsSheet(): JSX.Element {
  const open = useSettingsSheet((s) => s.open);
  const tab = useSettingsSheet((s) => s.tab);
  const close = useSettingsSheet((s) => s.close);

  // In the header's row, not floating over it: a floating close covers
  // whichever tab the strip scrolls under it.
  const closeButton = (
    <SheetClose asChild>
      <Button
        variant="ghost"
        size={isPhoneBuild() ? "icon-touch" : "icon-sm"}
        className="shrink-0 bg-secondary"
      >
        <HugeiconsIcon icon={Cancel01Icon} strokeWidth={2} />
        <span className="sr-only">Close</span>
      </Button>
    </SheetClose>
  );

  return (
    <Sheet open={open} onOpenChange={(next) => !next && close()}>
      <SheetContent
        side="bottom"
        aria-describedby={undefined}
        showCloseButton={false}
        data-whole-screen=""
        // The whole screen, not a sheet rising part way: square to the
        // screen's own corners, and its page pads itself. Every inset is
        // said again after the zero: it reaches the status bar, and sideways
        // the notch stands at a side, where Close would sit under it. Those
        // insets take the page's colour, so they read as its edge and never
        // as a band laid over its last row.
        className="h-dvh gap-0 bg-background data-[side=bottom]:h-dvh data-[side=bottom]:rounded-none data-[side=bottom]:border-t-0 data-[side=bottom]:p-0 data-[side=bottom]:pt-[var(--safe-top)] data-[side=bottom]:pr-[var(--safe-right)] data-[side=bottom]:pb-[var(--safe-bottom)] data-[side=bottom]:pl-[var(--safe-left)]"
      >
        <SheetTitle className="sr-only">Settings</SheetTitle>
        <Suspense
          fallback={
            <div className="flex items-start justify-between p-4">
              <div className="text-body text-muted-foreground" role="status">
                Loading settings…
              </div>
              {closeButton}
            </div>
          }
        >
          <LazySettingsApp
            key={tab}
            embedded
            initialTab={tab}
            headerEnd={closeButton}
          />
        </Suspense>
      </SheetContent>
    </Sheet>
  );
}
