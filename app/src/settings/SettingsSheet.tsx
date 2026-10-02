import { Sheet, SheetContent, SheetTitle } from "@/components/ui/sheet";
import { useSettingsSheet } from "@/modules/settings/settingsSheet";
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

  return (
    <Sheet open={open} onOpenChange={(next) => !next && close()}>
      <SheetContent
        side="bottom"
        aria-describedby={undefined}
        // The whole screen, not a sheet rising part way: square to the
        // screen's own corners, and its page pads itself.
        className="h-dvh gap-0 data-[side=bottom]:h-dvh data-[side=bottom]:rounded-none data-[side=bottom]:border-t-0 data-[side=bottom]:p-0 data-[side=bottom]:pt-[var(--safe-top)] [&>[data-slot=sheet-close]]:top-[calc(var(--safe-top)+0.5rem)] [&>[data-slot=sheet-close]]:right-3"
      >
        <SheetTitle className="sr-only">Settings</SheetTitle>
        <Suspense
          fallback={
            <div className="p-4 text-sm text-muted-foreground" role="status">
              Loading settings…
            </div>
          }
        >
          <LazySettingsApp key={tab} embedded initialTab={tab} />
        </Suspense>
      </SheetContent>
    </Sheet>
  );
}
