/**
 * What the person is told when handwriting cannot simply land: text waiting on
 * a send, a kept picture that is not attached, and text whose box has gone.
 * Nothing here is routine status: each one stands for words or a picture the
 * person would otherwise believe went somewhere.
 */

import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { CopyText } from "@/features/kanban/CopyText";
import { useTap } from "@/modules/terminal/lib/useTap";
import type { ReactElement } from "react";
import { type LeftInk, useLeftInk } from "./leftInk";

/** Why a box holds Send while its kept picture is not attached. */
export const PICTURE_HOLDS_SEND =
  "Send waits: your picture is not attached. Drop the picture to send.";

/** What the shell says of a kept picture whose box has gone. */
export const PICTURE_LEFT =
  "Your kept picture is not attached. It stays on this iPad. You cannot open it from Hylla yet.";

/** On a finger's lift: iOS WebKit can hold the click back. */
function TapButton({
  words,
  onTap,
}: {
  words: string;
  onTap: () => void;
}): ReactElement {
  const tap = useTap(onTap);
  return (
    <Button
      type="button"
      variant="outline"
      size="touch"
      // Taken, focus would leave the box and the keyboard would go with it.
      onMouseDown={(e) => e.preventDefault()}
      {...tap}
    >
      {words}
    </Button>
  );
}

/** Text that came back while a send holds the box. */
export function HeldWordsAlert(): ReactElement {
  return (
    <Alert data-testid="ink-held">
      <AlertTitle>Your handwriting is waiting</AlertTitle>
      <AlertDescription>
        It goes in the box when this send ends.
      </AlertDescription>
    </Alert>
  );
}

/**
 * A kept picture that came back and is not attached. It is never deleted here:
 * dropping it only lets Send go without it.
 */
export function KeptPictureAlert({
  takesFiles,
  holdsSend,
  onDone,
}: {
  /** Whether this box takes files at all, so what is missing is Hylla's. */
  takesFiles: boolean;
  /**
   * Whether Send waits on the picture. Where it does not, as on a card that
   * closed, nothing goes without the picture, so there is only this to close.
   */
  holdsSend: boolean;
  onDone: () => void;
}): ReactElement {
  return (
    <Alert variant="destructive" data-tone="error">
      <AlertTitle>Your picture is not attached</AlertTitle>
      <AlertDescription>
        {takesFiles
          ? "Hylla cannot attach kept handwriting yet."
          : "This box cannot take a picture."}
        <br />
        The picture stays on this iPad. You cannot open it from Hylla yet.
        <br />
        Your text is in the box.
      </AlertDescription>
      <div className="mt-1.5">
        <TapButton
          words={holdsSend ? "Drop the picture" : "Close"}
          onTap={onDone}
        />
      </div>
    </Alert>
  );
}

function LeftInkAlert({ ink }: { ink: LeftInk }): ReactElement {
  const close = useLeftInk((s) => s.close);
  return (
    <Alert variant="destructive" data-tone="error" className="shadow-md">
      <AlertTitle>
        {ink.words === undefined
          ? "Your handwriting needs a look"
          : "The box for your handwriting has gone"}
      </AlertTitle>
      {ink.says !== undefined && (
        <AlertDescription>{ink.says}</AlertDescription>
      )}
      {ink.words !== undefined && (
        <>
          <AlertDescription>
            Copy your text now. Hylla keeps it only until you close this.
          </AlertDescription>
          <Textarea
            aria-label="Your handwriting"
            readOnly
            value={ink.words}
            maxLines={6}
            className="mt-1.5 text-foreground"
          />
        </>
      )}
      <div className="mt-1.5 flex flex-wrap items-center gap-x-3 gap-y-1">
        {ink.words !== undefined && <CopyText text={ink.words} words="Copy" />}
        <TapButton words="Close" onTap={() => close(ink.id)} />
      </div>
    </Alert>
  );
}

/** Mounted once, in the phone's shell, so a box going takes nothing with it. */
export function LeftInkAlerts(): ReactElement | null {
  const left = useLeftInk((s) => s.left);
  if (left.length === 0) return null;
  return (
    <div
      data-testid="ink-left"
      className="fixed inset-x-4 top-[calc(env(safe-area-inset-top)+0.5rem)] z-50 flex max-h-[80dvh] flex-col gap-2 overflow-y-auto"
    >
      {left.map((ink) => (
        <LeftInkAlert key={ink.id} ink={ink} />
      ))}
    </div>
  );
}
