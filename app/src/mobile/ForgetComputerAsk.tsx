import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { focusWithRing } from "@/components/ui/button";
import { type DeviceKind, deviceKind } from "@/lib/deviceKind";
import * as React from "react";

/** What the dialog says, by why the person is forgetting. */
export function forgetComputerWords(
  damaged: boolean,
  kind: DeviceKind | null = deviceKind(),
): { title: string; body: [string, string] } {
  const device = `this ${kind ?? "device"}`;
  const drafts = "Text you typed here and did not send will be deleted.";
  return {
    title: "Forget this computer?",
    body: damaged
      ? [
          `The saved link to it is damaged, so ${device} cannot open its board or terminals.`,
          drafts,
        ]
      : [
          `${capital(device)} will no longer open this computer's board and terminals.`,
          drafts,
        ],
  };
}

function capital(s: string): string {
  return s.charAt(0).toUpperCase() + s.slice(1);
}

/**
 * Asks before a pairing ends: the end deletes what the person typed and did
 * not send, and only a new pairing brings the board back. As the board's
 * delete asks: Cancel is the filled one, nearest the thumb, and focus starts
 * on it. `action` names the button that asked, and the confirm repeats it.
 */
export function ForgetComputerAsk({
  open,
  damaged = false,
  action,
  onCancel,
  onConfirm,
}: {
  open: boolean;
  damaged?: boolean;
  action: string;
  onCancel: () => void;
  onConfirm: () => void;
}): React.ReactElement {
  const words = forgetComputerWords(damaged);
  const opener = React.useRef<HTMLElement | null>(null);
  return (
    <AlertDialog open={open} onOpenChange={(next) => !next && onCancel()}>
      <AlertDialogContent
        data-readable=""
        data-testid="forget-computer-ask"
        onOpenAutoFocus={(e) => {
          // Focus is still on what opened the ask: kept to give it back.
          opener.current =
            document.activeElement instanceof HTMLElement
              ? document.activeElement
              : null;
          // Land on Cancel: forgetting must be a deliberate move.
          e.preventDefault();
          const cancel = (
            e.currentTarget as HTMLElement
          ).querySelector<HTMLElement>("[data-ask-cancel]");
          if (cancel !== null) focusWithRing(cancel);
        }}
        onCloseAutoFocus={(e) => {
          // Back to the control that asked, where the reader was. The ask
          // has no Radix trigger, which would otherwise take it.
          const back = opener.current;
          opener.current = null;
          if (back?.isConnected) {
            e.preventDefault();
            back.focus();
          }
        }}
      >
        <AlertDialogHeader>
          <AlertDialogTitle className="break-words">
            {words.title}
          </AlertDialogTitle>
          {/* Full width: the header grid otherwise shrinks it to its longest
              word run and wraps each short line. */}
          <AlertDialogDescription className="w-full">
            {words.body[0]}
            <br />
            {words.body[1]}
          </AlertDialogDescription>
        </AlertDialogHeader>
        {/* Stacked on a phone, Cancel is last: nearest the thumb, where iOS
            puts it, and the filled one, so the button the eye lands on first
            is never the one that acts. */}
        <AlertDialogFooter className="gap-4 sm:gap-2">
          <AlertDialogCancel
            data-ask-cancel
            variant="default"
            size="touch"
            className="font-bold"
          >
            Cancel
          </AlertDialogCancel>
          <AlertDialogAction
            variant="outline"
            size="touch"
            className="text-destructive"
            onClick={onConfirm}
          >
            {action}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
