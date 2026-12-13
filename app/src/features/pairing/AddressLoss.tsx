import {
  AlertDialog,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Button } from "@/components/ui/button";
import { openSettingsWindow } from "@/modules/settings/openSettingsWindow";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import * as React from "react";

type Loss = { address: string; tailscale: boolean };
const openPairing = () => openSettingsWindow("pairing");
export function AddressLoss({
  changeAddress = openPairing,
}: {
  changeAddress?: () => Promise<void>;
}) {
  const [loss, setLoss] = React.useState<Loss | null>(null);
  const [dismissed, setDismissed] = React.useState<string | null>(null);
  const [problem, setProblem] = React.useState(false);
  const [deferred, setDeferred] = React.useState(false);
  const button = React.useRef<HTMLButtonElement>(null);
  React.useEffect(() => {
    let live = true;
    let revision = 0;
    async function refresh() {
      const mine = ++revision;
      const view = await invoke<{ addressLoss: Loss | null }>(
        "remote_link_settings_show",
      );
      if (!live || mine !== revision) return;
      if (view.addressLoss) {
        const editing = document.activeElement?.closest(
          "input, textarea, [contenteditable=true], .xterm",
        );
        const dialog = document.querySelector(
          '[role="dialog"], [role="alertdialog"]:not([data-phone-address-loss])',
        );
        if (editing || dialog) setDeferred(true);
      } else setDeferred(false);
      setLoss(view.addressLoss ?? null);
      if (!view.addressLoss) {
        setDismissed(null);
        setProblem(false);
      }
    }
    const read = () => {
      void refresh().catch(() =>
        console.warn("Could not read the address status for paired devices"),
      );
    };
    const stop = listen("hylla://phone-address-changed", read);
    void stop.then(
      () => {
        if (live) read();
      },
      () => {
        if (live) read();
      },
    );
    return () => {
      live = false;
      void stop.then(
        (off) => off(),
        () => {},
      );
    };
  }, []);
  const announcement = (
    <p role="status" className="sr-only">
      {loss && deferred && dismissed !== loss.address
        ? "The address paired devices use to reach this computer has changed."
        : ""}
    </p>
  );
  if (!loss || dismissed === loss.address) return <>{announcement}</>;
  if (deferred)
    return (
      <>
        {announcement}
        <aside className="fixed bottom-4 right-4 z-40 rounded-lg border bg-background p-3">
          <p>
            The address paired devices use to reach this computer has changed.
          </p>
          <Button onClick={() => setDeferred(false)}>
            Review address change
          </Button>
        </aside>
      </>
    );
  return (
    <AlertDialog
      open
      onOpenChange={(open) => {
        if (!open) setDismissed(loss.address);
      }}
    >
      <AlertDialogContent
        data-phone-address-loss=""
        onOpenAutoFocus={(event) => {
          event.preventDefault();
          button.current?.focus();
        }}
      >
        <AlertDialogTitle>This computer’s address changed</AlertDialogTitle>
        <AlertDialogDescription>
          Paired devices can no longer reach this computer at {loss.address}.{" "}
          {loss.tailscale
            ? "Paired devices can still connect over Tailscale."
            : "This computer is not listening on Tailscale for paired devices."}{" "}
          Choose a new address in Pairing settings.
        </AlertDialogDescription>
        {problem && (
          <p role="alert">Could not open Pairing settings. Try again.</p>
        )}
        <Button
          ref={button}
          onClick={() => {
            void changeAddress().then(
              () => setDismissed(loss.address),
              () => setProblem(true),
            );
          }}
        >
          Change address
        </Button>
        <Button variant="outline" onClick={() => setDismissed(loss.address)}>
          Dismiss
        </Button>
      </AlertDialogContent>
    </AlertDialog>
  );
}
