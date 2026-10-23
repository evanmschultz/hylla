import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogTitle,
} from "@/components/ui/dialog";
import { isTauriRuntime } from "@/lib/hylla/transport";
import { cn } from "@/lib/utils";
import { openUrl } from "@tauri-apps/plugin-opener";
import { type ComponentProps, useRef, useState } from "react";

/** Native shells must hand links to the local OS, not a new embedded window. */
export function ExternalLink({
  href,
  children,
  className,
  title,
}: ComponentProps<"a">) {
  const trigger = useRef<HTMLButtonElement>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  if (!href) return <span>{children}</span>;

  async function open() {
    setError(null);
    setBusy(true);
    try {
      if (!href) throw new Error("The link has no destination.");
      if (isTauriRuntime()) await openUrl(href);
      else window.open(href, "_blank", "noopener,noreferrer");
      setAsking(false);
    } catch (cause) {
      setError(String(cause));
      setAsking(true);
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <button
        ref={trigger}
        type="button"
        title={title ?? href}
        className={cn(
          "cursor-pointer text-primary underline underline-offset-4 [overflow-wrap:anywhere]",
          className,
        )}
        onClick={(event) => {
          event.preventDefault();
          if (event.metaKey) void open();
          else {
            setError(null);
            setAsking(true);
          }
        }}
      >
        {children}
      </button>
      <Dialog open={asking} onOpenChange={setAsking}>
        <DialogContent
          showCloseButton={false}
          onOpenAutoFocus={(event) => {
            event.preventDefault();
            cancel.current?.focus();
          }}
          onCloseAutoFocus={(event) => {
            event.preventDefault();
            trigger.current?.focus();
          }}
        >
          <DialogTitle>Open external link?</DialogTitle>
          <DialogDescription>
            This link opens in your default browser.
          </DialogDescription>
          <p className="break-all text-body">{href}</p>
          {error && (
            <p role="alert" className="text-destructive">
              Could not open link: {error}
            </p>
          )}
          <DialogFooter>
            <Button
              variant="outline"
              onClick={() => {
                void navigator.clipboard
                  .writeText(href)
                  .catch((cause) => setError(String(cause)));
              }}
            >
              Copy link
            </Button>
            <Button
              ref={cancel}
              variant="outline"
              onClick={() => setAsking(false)}
            >
              Cancel
            </Button>
            <Button disabled={busy} onClick={() => void open()}>
              Open link
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}
