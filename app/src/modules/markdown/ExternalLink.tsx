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

/**
 * The schemes the opener's default URL scope grants, on the desktop and the
 * phone alike. Any other href (a relative path, an anchor, a script or file
 * URL) would only be refused by the OS hand-off, so it is never offered.
 */
const OPENABLE = new Map([
  ["http:", "This link opens in your default browser."],
  ["https:", "This link opens in your default browser."],
  ["mailto:", "This link opens a new email in your mail app."],
  // Which app takes the call differs by device, so the words name none.
  ["tel:", "This link starts a call to this number."],
]);

/** What opening `href` does, or null when the opener may not open it. */
function opensWith(href: string | undefined): string | null {
  if (!href) return null;
  try {
    return OPENABLE.get(new URL(href).protocol) ?? null;
  } catch {
    // Not an absolute URL, so nothing the OS can open.
    return null;
  }
}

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
  const opens = opensWith(href);
  if (href === undefined || opens === null) return <span>{children}</span>;
  const url = href;

  async function open() {
    setError(null);
    setBusy(true);
    try {
      if (isTauriRuntime()) await openUrl(url);
      else window.open(url, "_blank", "noopener,noreferrer");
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
        title={title ?? url}
        className={cn(
          "cursor-pointer rounded-sm text-primary underline underline-offset-4 [overflow-wrap:anywhere] focus-visible:outline-2 focus-visible:outline-ring",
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
          <DialogDescription>{opens}</DialogDescription>
          <p className="break-all text-body">{url}</p>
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
                  .writeText(url)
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
